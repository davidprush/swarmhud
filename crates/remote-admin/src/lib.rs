//! S10b: remote management from any SwarmHUD instance.
//!
//! * Read-only by default ([RemoteAdminMode::ReadOnly], node config remote_admin=read|manage). Status, roles, engine
//!   state, current model and the fit report are always readable by enrolled nodes; logs only when the target sets
//!   log_sharing=true, tail-limited and redacted.
//! * Mutating commands (drain, start/stop/restart engine, switch model, role change, role-change undo) need
//!   remote_admin=manage on the target and the typed phrase on the commanding Mac; role changes also need the typed
//!   S9 phrase on the target Mac itself.
//! * Every command is an HMAC-SHA256 signed record bound to (source, source boot, counter) and to the target's boot id,
//!   with S4/S7 replay semantics: forged -> 401, stale or conflicting counter -> 401 Replay, exact retry -> the cached
//!   signed receipt (no second effect), expired -> 401 Expired, target rebooted -> 409 BootMismatch.
//! * Failover (Thunderbolt -> Ethernet -> Wi-Fi) resends the identical signed bytes, so the target runs a command at most
//!   once. No receipt -> UNKNOWN plus a status read; unreachable -> OFFLINE; nothing is ever queued.
//! * Every decision goes into a fixed-size, hash-chained audit log with no secrets.
//!
//! Single-Mac HUDs are unaffected: with no peers nothing is sent and the local status still renders.

pub mod seal;
pub mod audit;
pub mod fleet_cli;
pub mod node;
pub mod sim;
pub mod wire;

pub use audit::{AuditEntry, AuditLog, AuditRecord};
pub use node::{Commander, Delivery, EngineState, IssueError, Network, Outcome, Receipt, Response, SignedCommand, Target};

use swarmhud_heal::cluster::{normalize_host, RoleSet};
use swarmhud_signing::sha::{hex, hmac_sha256, unhex};

/// Record version.
pub const VERSION: u8 = 1;
/// Longest command lifetime accepted, ms.
pub const MAX_TTL_MS: u64 = 60_000;
/// Longest log tail a target sends.
pub const LOG_TAIL_MAX: usize = 200;
/// Longest log line sent (characters).
pub const LOG_LINE_MAX: usize = 200;
/// Audit log capacity (entries).
pub const AUDIT_CAPACITY: usize = 256;

const CMD_DOMAIN: &[u8] = b"swarmhud-s10-remote-command\0";
const RCPT_DOMAIN: &[u8] = b"swarmhud-s10-remote-receipt\0";

/// Local remote-management setting on a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteAdminMode {
    /// Default: read-only actions only; every mutating command is refused.
    ReadOnly,
    /// Opted in with the typed phrase: mutating commands allowed (still phrase-gated).
    Manage,
}
impl RemoteAdminMode {
    /// Config value.
    pub fn as_str(self) -> &'static str { match self { RemoteAdminMode::ReadOnly => "read", RemoteAdminMode::Manage => "manage" } }
    /// Parse a config value; anything other than exactly "manage" is read-only (fail closed).
    pub fn parse(s: &str) -> RemoteAdminMode { if s.trim() == "manage" { RemoteAdminMode::Manage } else { RemoteAdminMode::ReadOnly } }
}

/// Target-side policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetPolicy {
    /// remote_admin=read|manage.
    pub mode: RemoteAdminMode,
    /// log_sharing=true lets enrolled nodes read a redacted log tail.
    pub log_sharing: bool,
}
impl Default for TargetPolicy {
    fn default() -> Self { TargetPolicy { mode: RemoteAdminMode::ReadOnly, log_sharing: false } }
}
impl TargetPolicy {
    /// Read remote_admin= and log_sharing= from a node config (the file written by tools/fleet/swarmhud-fleet-s10.zsh);
    /// missing or unknown values stay off.
    pub fn from_conf(text: &str) -> TargetPolicy {
        let mut p = TargetPolicy::default();
        for line in text.lines() {
            let l = line.trim();
            if let Some(v) = l.strip_prefix("remote_admin=") { p.mode = RemoteAdminMode::parse(v); }
            if let Some(v) = l.strip_prefix("log_sharing=") { p.log_sharing = v.trim() == "true"; }
        }
        p
    }
}

/// Links in failover order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Link { Thunderbolt, Ethernet, WiFi }
impl Link {
    /// Failover order.
    pub const ORDER: [Link; 3] = [Link::Thunderbolt, Link::Ethernet, Link::WiFi];
    /// Label.
    pub fn as_str(self) -> &'static str { match self { Link::Thunderbolt => "thunderbolt", Link::Ethernet => "ethernet", Link::WiFi => "wifi" } }
}

/// A remote action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Read: node status (includes fit).
    Status,
    /// Read: roles.
    Roles,
    /// Read: engine state.
    EngineState,
    /// Read: current and default model.
    CurrentModel,
    /// Read: fit report.
    FitReport,
    /// Read: redacted log tail (target must allow log sharing).
    Logs { lines: u32 },
    /// Drain the engine (finish current work, take no more).
    Drain,
    /// Start the engine.
    StartEngine,
    /// Stop the engine.
    StopEngine,
    /// Restart the engine.
    RestartEngine,
    /// Switch the running model; the stored default changes only with make_default.
    SwitchModel { model: String, make_default: bool },
    /// Change roles (target must confirm with the S9 phrase).
    ChangeRoles { roles: RoleSet },
    /// Undo the latest role change (target must confirm with the S9 phrase).
    UndoRoleChange,
}

impl Action {
    /// Wire name.
    pub fn name(&self) -> &'static str {
        match self {
            Action::Status => "status", Action::Roles => "roles", Action::EngineState => "engine_state", Action::CurrentModel => "current_model",
            Action::FitReport => "fit_report", Action::Logs { .. } => "logs", Action::Drain => "drain", Action::StartEngine => "start_engine",
            Action::StopEngine => "stop_engine", Action::RestartEngine => "restart_engine", Action::SwitchModel { .. } => "switch_model",
            Action::ChangeRoles { .. } => "change_roles", Action::UndoRoleChange => "undo_role_change",
        }
    }
    /// Canonical args.
    pub fn args(&self) -> String {
        match self {
            Action::Logs { lines } => format!("lines={lines}"),
            Action::SwitchModel { model, make_default } => format!("model={model};make_default={make_default}"),
            Action::ChangeRoles { roles } => format!("roles={roles}"),
            _ => String::new(),
        }
    }
    /// Parse a wire name and args.
    pub fn parse(name: &str, args: &str) -> Option<Action> {
        let kv = |k: &str| args.split(';').find_map(|p| p.strip_prefix(k).and_then(|r| r.strip_prefix('=')));
        Some(match name {
            "status" if args.is_empty() => Action::Status,
            "roles" if args.is_empty() => Action::Roles,
            "engine_state" if args.is_empty() => Action::EngineState,
            "current_model" if args.is_empty() => Action::CurrentModel,
            "fit_report" if args.is_empty() => Action::FitReport,
            "logs" => Action::Logs { lines: kv("lines")?.parse().ok()? },
            "drain" if args.is_empty() => Action::Drain,
            "start_engine" if args.is_empty() => Action::StartEngine,
            "stop_engine" if args.is_empty() => Action::StopEngine,
            "restart_engine" if args.is_empty() => Action::RestartEngine,
            "switch_model" => Action::SwitchModel { model: kv("model")?.to_string(), make_default: match kv("make_default")? { "true" => true, "false" => false, _ => return None } },
            "change_roles" => Action::ChangeRoles { roles: RoleSet::parse(kv("roles")?).ok()? },
            "undo_role_change" if args.is_empty() => Action::UndoRoleChange,
            _ => return None,
        }).filter(|a| a.args() == args)
    }
    /// Changes something on the target.
    pub fn is_mutating(&self) -> bool {
        !matches!(self, Action::Status | Action::Roles | Action::EngineState | Action::CurrentModel | Action::FitReport | Action::Logs { .. })
    }
    /// Needs the typed S9 confirmation on the target Mac.
    pub fn needs_target_confirm(&self) -> bool { matches!(self, Action::ChangeRoles { .. } | Action::UndoRoleChange) }
    /// Typed phrase for a mutating action on dst (None for read-only actions). Role phrases are the S9 ones.
    pub fn phrase(&self, dst: &str) -> Option<String> {
        let d = normalize_host(dst).to_ascii_uppercase();
        Some(match self {
            Action::Drain => format!("DRAIN SWARMHUD ON {d}"),
            Action::StartEngine => format!("START SWARMHUD ENGINE ON {d}"),
            Action::StopEngine => format!("STOP SWARMHUD ENGINE ON {d}"),
            Action::RestartEngine => format!("RESTART SWARMHUD ENGINE ON {d}"),
            Action::SwitchModel { model, make_default } => format!("SWITCH SWARMHUD MODEL ON {d} TO {model}{}", if *make_default { " AS DEFAULT" } else { "" }),
            Action::ChangeRoles { roles } => format!("CHANGE SWARMHUD ROLES ON {d} TO {}", roles.to_string().to_ascii_uppercase()),
            Action::UndoRoleChange => format!("UNDO SWARMHUD ROLE CHANGE ON {d}"),
            _ => return None,
        })
    }
}

/// A command record (signed as its canonical text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// Record version.
    pub version: u8,
    /// Idempotent command id.
    pub command_id: String,
    /// Action and args.
    pub action: Action,
    /// Source host (normalised).
    pub src: String,
    /// Target host (normalised).
    pub dst: String,
    /// Source boot id.
    pub src_boot: u64,
    /// Target boot id the command is bound to.
    pub dst_boot: u64,
    /// Per-lane counter (source -> target).
    pub counter: u64,
    /// Issue time, ms.
    pub issued_at_ms: u64,
    /// Expiry, ms.
    pub expires_at_ms: u64,
    /// Phrase typed on the commanding Mac (empty for read-only actions).
    pub phrase: String,
}

fn clean_field(s: &str) -> bool { !s.contains('\n') && !s.contains('\r') }

impl Command {
    /// Canonical text (the signed bytes, without the tag line).
    pub fn canonical(&self) -> String {
        format!("SRA1\nversion={}\ncommand_id={}\naction={}\nargs={}\nsrc={}\ndst={}\nsrc_boot={:016x}\ndst_boot={:016x}\ncounter={}\nissued_at_ms={}\nexpires_at_ms={}\nphrase={}\n",
            self.version, self.command_id, self.action.name(), self.action.args(), self.src, self.dst, self.src_boot, self.dst_boot,
            self.counter, self.issued_at_ms, self.expires_at_ms, self.phrase)
    }
    /// Fields are well-formed (no newlines; host names normalised).
    pub fn well_formed(&self) -> bool {
        [self.command_id.as_str(), &self.action.args(), &self.src, &self.dst, &self.phrase].iter().all(|s| clean_field(s))
            && normalize_host(&self.src) == self.src && normalize_host(&self.dst) == self.dst && !self.src.is_empty() && !self.dst.is_empty()
    }
}

/// HMAC-SHA256 tag of a command's canonical text.
pub fn command_tag(key: &[u8; 32], canonical: &[u8]) -> [u8; 32] {
    let mut m = CMD_DOMAIN.to_vec(); m.extend_from_slice(canonical); hmac_sha256(key, &m)
}
/// HMAC-SHA256 tag of a receipt's canonical text.
pub fn receipt_tag(key: &[u8; 32], canonical: &[u8]) -> [u8; 32] {
    let mut m = RCPT_DOMAIN.to_vec(); m.extend_from_slice(canonical); hmac_sha256(key, &m)
}

/// Sign a command: canonical text plus a tag line.
pub fn sign(key: &[u8; 32], c: &Command) -> Vec<u8> {
    let canon = c.canonical();
    let tag = command_tag(key, canon.as_bytes());
    format!("{canon}tag={}\n", hex(&tag)).into_bytes()
}

/// Split signed bytes into (canonical, tag).
pub fn split_tag(wire: &[u8]) -> Option<(&[u8], [u8; 32])> {
    let text = std::str::from_utf8(wire).ok()?;
    let body = text.strip_suffix('\n')?;
    let at = body.rfind("\ntag=")?;
    let tag = unhex(&body[at + 5..], 32)?;
    let mut t = [0u8; 32]; t.copy_from_slice(&tag);
    Some((&wire[..at + 1], t))
}

/// Parse a command's canonical text (strict: every field once, in order).
pub fn parse_command(canonical: &[u8]) -> Option<Command> {
    let text = std::str::from_utf8(canonical).ok()?;
    let mut it = text.strip_suffix('\n')?.split('\n');
    if it.next()? != "SRA1" { return None; }
    let mut f = |k: &str| it.next().and_then(|l| l.strip_prefix(k)).and_then(|l| l.strip_prefix('=')).map(str::to_string);
    let version: u8 = f("version")?.parse().ok()?;
    let command_id = f("command_id")?;
    let name = f("action")?; let args = f("args")?;
    let src = f("src")?; let dst = f("dst")?;
    let src_boot = u64::from_str_radix(&f("src_boot")?, 16).ok()?;
    let dst_boot = u64::from_str_radix(&f("dst_boot")?, 16).ok()?;
    let counter = f("counter")?.parse().ok()?;
    let issued_at_ms = f("issued_at_ms")?.parse().ok()?;
    let expires_at_ms = f("expires_at_ms")?.parse().ok()?;
    let phrase = f("phrase")?;
    if it.next().is_some() || version != VERSION { return None; }
    let c = Command { version, command_id, action: Action::parse(&name, &args)?, src, dst, src_boot, dst_boot, counter, issued_at_ms, expires_at_ms, phrase };
    (c.canonical().as_bytes() == canonical && c.well_formed()).then_some(c)
}

const SENSITIVE: [&str; 9] = ["key", "secret", "token", "password", "passwd", "tag", "hmac", "auth", "cookie"];

fn sensitive_name(s: &str) -> bool { let l = s.to_ascii_lowercase(); SENSITIVE.iter().any(|k| l.contains(k)) }

fn secret_looking(tok: &str) -> bool {
    let mut run = 0usize; let mut best = 0usize;
    for c in tok.chars() { if c.is_ascii_hexdigit() { run += 1; best = best.max(run); } else { run = 0; } }
    best >= 32 || (tok.len() >= 40 && tok.chars().all(|c| c.is_ascii_alphanumeric() || "+/=_-".contains(c)))
}

/// Redact one log line: values of key/secret/token/password/tag-like names and long hex or base64 runs become
/// `[redacted]`; control characters are dropped; the line is cut to LOG_LINE_MAX characters.
pub fn redact(line: &str) -> String {
    let clean: String = line.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let mut out: Vec<String> = Vec::new();
    let mut redact_next = false;
    for tok in clean.split(' ') {
        if redact_next && !tok.is_empty() { out.push("[redacted]".into()); redact_next = false; continue; }
        if let Some(i) = tok.find(['=', ':']) {
            let (name, rest) = tok.split_at(i);
            if sensitive_name(name) {
                if rest.len() > 1 { out.push(format!("{name}{}[redacted]", &rest[..1])); } else { out.push(tok.to_string()); redact_next = true; }
                continue;
            }
        }
        out.push(if secret_looking(tok) { "[redacted]".into() } else { tok.to_string() });
    }
    out.join(" ").chars().take(LOG_LINE_MAX).collect()
}
