//! `swarmhud fleet ...`: the S10 command-line surface (never draws the HUD; the default `swarmhud` invocation is
//! unchanged). Reads each enrolled node's signed /swarm/status, prints the advisory fit matrix, fetches redacted logs and
//! sends HMAC-SHA256 signed management commands behind a simple Proceed? [y/n] confirmation on this Mac.

use std::io::{self, BufRead, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use swarmhud_fit::SwarmFitMatrix;
use swarmhud_heal::cluster::{normalize_host, RoleSet};
use crate::wire::{self, UdpLanes, KEY_ACCOUNT};
use crate::{Action, Commander, Outcome};
use swarmhud_signing::keychain::KeychainStore;
use swarmhud_signing::keys::{os_random, KeyItem, KeyStore};
use swarmhud_signing::sha::unhex;

const USAGE: &str = "usage: swarmhud fleet [--peers FILE] [--keychain PATH] [--swarm N] [--as HOST] [--timeout-ms N] COMMAND
  status                         signed /swarm/status of every enrolled node (roles, engine, model, remote_admin, live self-heal state)
  fit                            nodes x models fit matrix (memory = estimate, speed = measured or not measured; advisory only)
  logs NODE [LINES]              redacted log tail (only if NODE allows log_sharing)
  drain|start|stop|restart NODE  engine control (confirms with Proceed? [y/n] here; NODE must be remote_admin=manage)
  switch-model NODE MODEL [--default]
  role NODE ROLE [--admin read|manage]
                                 assign role (doctor|witness|owner) to NODE (local config or signed remote) with Proceed? [y/n]
  admin NODE read|manage         set local NODE remote_admin level (read|manage, mode 0600) with Proceed? [y/n]
  change-roles NODE ROLES        confirms with Proceed? [y/n]; NODE refuses role changes while its HUD owns the terminal
  undo-role-change NODE          confirms with Proceed? [y/n]; NODE refuses role changes while its HUD owns the terminal
peers file lines: HOST TB_ADDR ETH_ADDR WIFI_ADDR HTTP_ADDR (ip:port, - for none); default ~/.config/swarmhud/fleet-s10-peers.txt
exit: 0 ok/receipt, 1 some node offline or unverified, 2 usage, 3 setup, 4 not confirmed ([y/n]) or issue refused here, 5 refused by target, 6 UNKNOWN, 7 OFFLINE";

struct Peer { host: String, lanes: [Option<SocketAddr>; 3], http: Option<SocketAddr> }
/// Real engine stop/start waits for the OS process (SIGTERM, up to 5 s, then SIGKILL; or the new listener).
const ENGINE_TIMEOUT_MS: u64 = 10_000;

struct Ctx { me: String, peers: Vec<Peer>, key: [u8; 32], timeout: u64 }

enum St { Offline, BadSig, Ok(String) }

#[cfg(target_os = "macos")]
#[link(name = "Security", kind = "framework")]
extern "C" {
    fn SecKeychainSetUserInteractionAllowed(state: u8) -> i32;
    fn SecKeychainCopyDefault(kc: *mut *const std::ffi::c_void) -> i32;
    fn SecKeychainOpen(path: *const std::os::raw::c_char, kc: *mut *const std::ffi::c_void) -> i32;
    fn SecKeychainGetStatus(kc: *const std::ffi::c_void, status: *mut u32) -> i32;
}
#[cfg(target_os = "macos")]
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" { fn CFRelease(p: *const std::ffi::c_void); }

/// S10 pass 5b: a locked keychain makes SecItemCopyMatching look like "no item" (locked keychains are skipped), so
/// every S10 Keychain step first asks the keychain itself (SecKeychainGetStatus): locked = a plain STOP, nothing done.
/// path None = the user's default keychain (the login keychain on David's Macs).
pub fn keychain_unlocked(path: Option<&std::path::Path>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let mut kc: *const std::ffi::c_void = std::ptr::null();
        // SAFETY: out-pointer calls into Security.framework; the returned keychain ref is released below.
        let rc = unsafe {
            match path {
                Some(p) => match std::ffi::CString::new(p.as_os_str().as_bytes()) { Ok(c) => SecKeychainOpen(c.as_ptr(), &mut kc), Err(_) => -50 },
                None => SecKeychainCopyDefault(&mut kc),
            }
        };
        if rc != 0 || kc.is_null() { return Err(keychain_plain(&format!("opening the keychain failed: OSStatus {rc}"))); }
        let mut st = 0u32;
        // SAFETY: kc is a valid keychain ref from the call above; released exactly once.
        let rc = unsafe { let r = SecKeychainGetStatus(kc, &mut st); CFRelease(kc); r };
        if rc != 0 { return Err(keychain_plain(&format!("SecKeychainGetStatus failed: OSStatus {rc}"))); }
        if st & 1 == 0 { return Err(keychain_plain("the keychain is locked: OSStatus -25308")); }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = path;
    Ok(())
}

/// S10 pass 5b: no Keychain UI from this process. A locked keychain or an item that would need a consent or unlock
/// dialog then fails at once with errSecInteractionNotAllowed (-25308) instead of waiting on a prompt (SSH, no GUI).
pub fn no_keychain_prompts() {
    #[cfg(target_os = "macos")]
    // SAFETY: plain C call with a boolean argument; it only sets the process-wide Keychain UI flag.
    unsafe { SecKeychainSetUserInteractionAllowed(0); }
}

/// Plain words for the Keychain failures a paste block can hit (the OSStatus is kept at the end).
pub fn keychain_plain(m: &str) -> String {
    let why = if m.contains("OSStatus -25308") {
        "this Mac's login keychain is locked, or this session cannot show a Keychain prompt (errSecInteractionNotAllowed). Log in on this Mac's own screen so its login keychain is unlocked, then paste the block again"
    } else if m.contains("OSStatus -25293") {
        "this Mac's login keychain refused the request (errSecAuthFailed). Unlock it on this Mac's own screen, then paste the block again"
    } else if m.contains("OSStatus -25294") || m.contains("OSStatus -25295") {
        "this Mac's keychain could not be opened (no such keychain / invalid keychain)"
    } else if m.contains("OSStatus -128") {
        "the Keychain request was cancelled"
    } else { return m.to_string() };
    format!("STOP: {why}. Nothing changed. ({m})")
}

/// Shown when fleet start reaches a node whose engine launch command is not set (wiring=unconfigured).
fn engine_help(dst: &str) {
    println!("HOW TO SET IT: {dst} has no engine launch command, so start did nothing (nothing was started).");
    println!("  No local MLX engine launcher command is configured on this Mac yet.");
    println!("  On {dst}, add one line to ~/.config/swarmhud/engine-s10.conf (create the file if it is missing):");
    println!("    engine_cmd=<the command that starts your MLX server on 127.0.0.1:18430>");
    println!("  For example, the S3 benchmark command: engine_cmd=mlx_lm.server --model mlx-community/Qwen3.5-4B-MLX-4bit --host 127.0.0.1 --port 18430");
    println!("  Optional: engine_port=<port> when the engine is not on 18430. Then run: swarmhud fleet start {dst}");
}

/// Entry point for `swarmhud fleet ARGS` (runs inside swarmhud-s10-net, the one binary that reads the swarm key); returns the exit code.
pub fn main(args: &[String]) -> i32 {
    no_keychain_prompts();
    match run(args) {
        Ok(c) => c,
        Err((c, e)) => { eprintln!("swarmhud fleet: {e}"); c }
    }
}

type R<T> = Result<T, (i32, String)>;
fn setup<E: std::fmt::Display>(e: E) -> (i32, String) { (3, keychain_plain(&e.to_string())) }
fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

fn addr(s: &str) -> R<Option<SocketAddr>> {
    if s == "-" { return Ok(None); }
    s.parse().map(Some).map_err(|_| (3, format!("bad address '{s}' in the peer table")))
}

fn run(args: &[String]) -> R<i32> {
    let mut peers_path: Option<PathBuf> = None;
    let mut kc: Option<PathBuf> = std::env::var_os("SWARMHUD_S10_KEYCHAIN").or_else(|| std::env::var_os("SWARMHUD_FLEET_KEYCHAIN")).map(PathBuf::from);
    let mut swarm: u32 = std::env::var("SWARMHUD_S10_SWARM").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let mut me: Option<String> = None;
    let mut timeout: u64 = wire::LANE_TIMEOUT_MS;
    let mut i = 0;
    let val = |i: usize| args.get(i + 1).cloned().ok_or((2, format!("{} needs a value\n{USAGE}", args[i])));
    while i < args.len() && args[i].starts_with("--") {
        match args[i].as_str() {
            "--peers" => peers_path = Some(PathBuf::from(val(i)?)),
            "--keychain" => kc = Some(PathBuf::from(val(i)?)),
            "--swarm" => swarm = val(i)?.parse().map_err(|_| (2, "--swarm needs a number".to_string()))?,
            "--as" => me = Some(val(i)?),
            "--timeout-ms" => timeout = val(i)?.parse().map_err(|_| (2, "--timeout-ms needs a number".to_string()))?,
            "-h" | "--help" => { println!("{USAGE}"); return Ok(0); }
            o => return Err((2, format!("unknown option {o}\n{USAGE}"))),
        }
        i += 2;
    }
    let rest = &args[i..];
    let Some(cmd) = rest.first().map(String::as_str) else { return Err((2, USAGE.to_string())) };
    if cmd == "help" { println!("{USAGE}"); return Ok(0); }
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let peers_path = peers_path.or_else(|| std::env::var_os("SWARMHUD_S10_PEERS").map(PathBuf::from)).unwrap_or_else(|| home.join(".config/swarmhud/fleet-s10-peers.txt"));
    let table = std::fs::read_to_string(&peers_path).map_err(|e| (3, format!("no peer table at {} ({e}): nothing sent", peers_path.display())))?;
    let mut peers = Vec::new();
    for l in table.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() != 5 { return Err((3, format!("peer table line '{l}' needs HOST TB ETH WIFI HTTP"))); }
        peers.push(Peer { host: normalize_host(f[0]), lanes: [addr(f[1])?, addr(f[2])?, addr(f[3])?], http: addr(f[4])? });
    }
    keychain_unlocked(kc.as_deref()).map_err(|e| (3, format!("{e} Nothing sent.")))?;
    let store = match kc { Some(kc) => KeychainStore::isolated(kc).map_err(setup)?, None => KeychainStore::user_default() };
    let raw = store.load(&KeyItem::new(swarm, KEY_ACCOUNT)).map_err(setup)?.ok_or((3, "swarm key not provisioned on this Mac (S10 provisioning): nothing sent".to_string()))?;
    let kv = unhex(std::str::from_utf8(&raw).map_err(setup)?, 32).ok_or((3, "swarm key item corrupt: nothing sent".to_string()))?;
    drop(store);
    let mut key = [0u8; 32];
    key.copy_from_slice(&kv);
    let me = normalize_host(&me.or_else(|| std::env::var("SWARMHUD_FLEET_AS").ok()).or_else(|| s9_mac(&home)).or_else(local_host).ok_or((3, "cannot tell this Mac's host name (use --as)".to_string()))?);
    let ctx = Ctx { me, peers, key, timeout };
    match cmd {
        "status" => {
            if rest.get(1).map(String::as_str) == Some("--json") {
                Ok(fleet_telemetry_json(&ctx))
            } else {
                Ok(status(&ctx))
            }
        }
        "fleet-telemetry" => Ok(fleet_telemetry_json(&ctx)),
        "fit" => Ok(fit(&ctx)),
        "logs" => {
            let node = rest.get(1).ok_or((2, USAGE.to_string()))?;
            let lines: u32 = rest.get(2).map(|s| s.parse().unwrap_or(20)).unwrap_or(20);
            command(&ctx, node, Action::Logs { lines })
        }
        "role" => {
            let node = rest.get(1).ok_or((2, USAGE.to_string()))?;
            let role_arg = rest.get(2).ok_or((2, USAGE.to_string()))?;
            let roles = RoleSet::parse(role_arg).map_err(|e| (2, format!("roles: {e:?}")))?;
            let mut admin_lvl: Option<&str> = None;
            if let Some(flag) = rest.get(3) {
                if flag == "--admin" {
                    let lvl = rest.get(4).map(String::as_str).ok_or((2, USAGE.to_string()))?;
                    if !matches!(lvl, "read" | "manage") { return Err((2, format!("invalid --admin level '{lvl}' (expected read|manage)\n{USAGE}"))); }
                    admin_lvl = Some(lvl);
                } else {
                    return Err((2, format!("unknown option '{flag}'\n{USAGE}")));
                }
            }
            fleet_role(&ctx, node, roles, admin_lvl)
        }
        "route-chat" | "chat-peer" => {
            let mut target_peer: Option<String> = None;
            let mut prompt: Option<String> = None;
            let mut max_tokens: u32 = 512;
            let mut enable_thinking = false;
            let mut k = 1usize;
            while k < rest.len() {
                match rest[k].as_str() {
                    "--peer" => {
                        k += 1;
                        target_peer = Some(rest.get(k).ok_or((2, "--peer needs a host".to_string()))?.clone());
                    }
                    "--prompt" => {
                        k += 1;
                        prompt = Some(rest.get(k).ok_or((2, "--prompt needs text".to_string()))?.clone());
                    }
                    "--max-tokens" => {
                        k += 1;
                        max_tokens = rest.get(k).ok_or((2, "--max-tokens needs a number".to_string()))?.parse().map_err(|_| (2, "bad --max-tokens".to_string()))?;
                    }
                    "--thinking" | "--enable-thinking" => { enable_thinking = true; }
                    "--no-thinking" => { enable_thinking = false; }
                    other if prompt.is_none() && !other.starts_with("--") => {
                        prompt = Some(other.to_string());
                    }
                    other => return Err((2, format!("unknown route-chat arg '{other}'"))),
                }
                k += 1;
            }
            let prompt_text = match prompt {
                Some(p) if p != "-" => p,
                _ => {
                    let mut buf = String::new();
                    let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf);
                    buf.trim().to_string()
                }
            };
            if prompt_text.is_empty() {
                return Err((2, "route-chat requires --prompt TEXT or stdin".to_string()));
            }
            Ok(route_chat(&ctx, target_peer.as_deref(), &prompt_text, max_tokens, enable_thinking))
        }
        "admin" => {
            let node = rest.get(1).ok_or((2, USAGE.to_string()))?;
            let lvl = rest.get(2).map(String::as_str).ok_or((2, USAGE.to_string()))?;
            if !matches!(lvl, "read" | "manage") { return Err((2, format!("invalid admin level '{lvl}' (expected read|manage)\n{USAGE}"))); }
            fleet_admin(&ctx, node, lvl)
        }
        "drain" | "start" | "stop" | "restart" | "switch-model" | "change-roles" | "undo-role-change" => {
            let node = rest.get(1).ok_or((2, USAGE.to_string()))?;
            let a = match cmd {
                "drain" => Action::Drain,
                "start" => Action::StartEngine,
                "stop" => Action::StopEngine,
                "restart" => Action::RestartEngine,
                "switch-model" => Action::SwitchModel { model: rest.get(2).ok_or((2, USAGE.to_string()))?.clone(), make_default: rest.get(3).map(String::as_str) == Some("--default") },
                "change-roles" => Action::ChangeRoles { roles: RoleSet::parse(rest.get(2).ok_or((2, USAGE.to_string()))?).map_err(|e| (2, format!("roles: {e:?}")))? },
                _ => Action::UndoRoleChange,
            };
            command(&ctx, node, a)
        }
        o => Err((2, format!("unknown fleet command '{o}'\n{USAGE}"))),
    }
}


/// Atomically update or insert a key=value line in a local config file (mode 0600 on unix).
pub fn upsert_conf_key(path: &std::path::Path, key: &str, value: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<String> = Vec::new();
    let mut replaced = false;
    let prefix = format!("{key}=");
    for line in existing.lines() {
        if line.trim_start().starts_with(&prefix) {
            lines.push(format!("{key}={value}"));
            replaced = true;
        } else {
            lines.push(line.to_string());
        }
    }
    if !replaced {
        lines.push(format!("{key}={value}"));
    }
    let mut body = lines.join("\n");
    body.push('\n');
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, body).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename {}: {e}", path.display())
    })
}

fn confirm_local_prompt(summary: &str) -> bool {
    println!("{summary}");
    print!("Proceed? [y/n] ");
    let _ = io::stdout().flush();
    let mut line = String::new();
    let _ = io::stdin().lock().read_line(&mut line);
    proceed_yes(&line)
}

fn fleet_role(ctx: &Ctx, node: &str, roles: RoleSet, admin_lvl: Option<&str>) -> Result<i32, (i32, String)> {
    let dst = normalize_host(node);
    if !ctx.peers.iter().any(|p| p.host == dst) {
        return Err((2, format!("unknown node '{node}' (not in peers file)")));
    }
    if dst == ctx.me {
        let extra = admin_lvl.map(|l| format!(" and remote_admin={l}")).unwrap_or_default();
        if !confirm_local_prompt(&format!("This updates local node {dst} roles to {roles}{extra}.")) {
            println!("REFUSED HERE: not confirmed (answer y to proceed); nothing changed");
            return Ok(4);
        }
        let home = PathBuf::from(std::env::var("HOME").map_err(|_| (3, "HOME not set".to_string()))?);
        let cdir = home.join(".config/swarmhud");
        upsert_conf_key(&cdir.join("node-s8.conf"), "roles", &roles.to_string()).map_err(|e| (3, e))?;
        if let Some(lvl) = admin_lvl {
            upsert_conf_key(&cdir.join("remote-admin-s10.conf"), "remote_admin", lvl).map_err(|e| (3, e))?;
        }
        println!("RECEIPT local role updated on {dst}: roles={roles}{extra}");
        return Ok(0);
    }
    if admin_lvl.is_some() {
        println!("REFUSED HERE: remote_admin level is a local owner policy on {dst}; run 'swarmhud fleet admin {dst} <read|manage>' on {dst}");
        return Ok(4);
    }
    command(ctx, node, Action::ChangeRoles { roles })
}

fn fleet_admin(ctx: &Ctx, node: &str, lvl: &str) -> Result<i32, (i32, String)> {
    let dst = normalize_host(node);
    if !ctx.peers.iter().any(|p| p.host == dst) {
        return Err((2, format!("unknown node '{node}' (not in peers file)")));
    }
    if dst != ctx.me {
        println!("REFUSED HERE: remote_admin level is a local owner policy on {dst}; run 'swarmhud fleet admin {dst} {lvl}' on {dst}");
        return Ok(4);
    }
    if !confirm_local_prompt(&format!("This updates local node {dst} remote_admin level to {lvl} (mode 0600).")) {
        println!("REFUSED HERE: not confirmed (answer y to proceed); nothing changed");
        return Ok(4);
    }
    let home = PathBuf::from(std::env::var("HOME").map_err(|_| (3, "HOME not set".to_string()))?);
    let cdir = home.join(".config/swarmhud");
    upsert_conf_key(&cdir.join("remote-admin-s10.conf"), "remote_admin", lvl).map_err(|e| (3, e))?;
    println!("RECEIPT local remote_admin updated on {dst}: remote_admin={lvl}");
    Ok(0)
}

/// This Mac as S9 named it (mac= in ~/.config/swarmhud/node-s8.conf).
fn s9_mac(home: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(home.join(".config/swarmhud/node-s8.conf")).ok()?.lines().find_map(|l| l.strip_prefix("mac=").map(str::to_string))
}

fn local_host() -> Option<String> {
    let o = std::process::Command::new("/usr/sbin/scutil").args(["--get", "LocalHostName"]).output().ok()?;
    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn http_candidates(me: &str, p: &Peer) -> Vec<SocketAddr> {
    let port = p.http.map(|a| a.port()).unwrap_or(18453);
    let mut out: Vec<SocketAddr> = Vec::new();
    let mut push = |sa: SocketAddr| { if !out.contains(&sa) { out.push(sa); } };
    if let Some(a) = p.http { push(a); }
    for lane in p.lanes.into_iter().flatten() { push(SocketAddr::new(lane.ip(), port)); }
    if p.host == me { push(SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port))); }
    out
}

fn fetch(ctx: &Ctx, p: &Peer) -> St {
    let cands = http_candidates(&ctx.me, p);
    if cands.is_empty() { return St::Offline; }
    let per_try_ms = ctx.timeout.clamp(250, 500);
    for a in cands {
        let body = wire::http_status(a, per_try_ms);
        if body.is_empty() { continue; }
        return match wire::verified_status(&body, &ctx.key) { Some(inner) => St::Ok(inner), None => St::BadSig };
    }
    St::Offline
}

/// S10 pass 9 (Option C): the live self-heal state word(s) of a node's signed "live" snapshot. The HUD never shows these;
/// this is the only place they appear: STEADY, PATCHING, HEALED, FAULT, HOLD: NO DOCTOR / NO WITNESS / NO DOCTOR OR WITNESS,
/// SELF-HEAL UNAVAILABLE (engine_cmd unset), joined with " + " when more than one applies (e.g. FAULT + HOLD: NO DOCTOR).
pub fn live_state(live: &str) -> String {
    let f = |k: &str| wire::json_field_str(live, k).unwrap_or_default();
    let (sh, h) = (f("self_heal"), f("health"));
    let mr = wire::json_field_raw(live, "missing_roles").unwrap_or("[]");
    let (d, w) = (mr.contains("\"Doctor\""), mr.contains("\"Witness\""));
    let mut parts: Vec<String> = Vec::new();
    if matches!(h.as_str(), "FAULT" | "PATCHING" | "HEALED") { parts.push(h.clone()); }
    if sh == "unavailable" { parts.push("SELF-HEAL UNAVAILABLE (engine_cmd unset)".into()); }
    else if sh == "held" { parts.push(match (d, w) { (true, true) => "HOLD: NO DOCTOR OR WITNESS", (true, false) => "HOLD: NO DOCTOR", (false, true) => "HOLD: NO WITNESS", _ => "HOLD" }.into()); }
    if parts.is_empty() { parts.push("STEADY".into()); }
    parts.join(" + ")
}

/// The LIVE line of `swarmhud fleet status` for one verified node.
pub fn live_line(live: Option<&str>) -> String {
    let Some(l) = live else { return "LIVE state=UNKNOWN self_heal=unknown (no live self-heal snapshot in the signed status yet)".into() };
    let f = |k: &str| wire::json_field_str(l, k).filter(|v| !v.is_empty()).unwrap_or_else(|| "-".into());
    let n = |k: &str| wire::json_field_raw(l, k).unwrap_or("?").to_string();
    let alive = wire::json_field_raw(l, "peers_alive").map(|a| a.matches('"').count() / 2).unwrap_or(0);
    format!("LIVE state={} self_heal={} health={} mode={} link={} peers_alive={alive} heals={}", live_state(l), f("self_heal"), f("health"), f("mode"), f("link"), n("heals"))
}

fn status(ctx: &Ctx) -> i32 {
    println!("SwarmHUD fleet status (signed /swarm/status, read-only; asked from {})", ctx.me);
    println!("{:<12} {:<22} {:<9} {:<40} {:<12} {:<11} SIGNATURE", "HOST", "ROLES", "ENGINE", "MODEL", "REMOTE_ADMIN", "LOG_SHARING");
    let (mut ok, mut off, mut bad) = (0, 0, 0);
    for p in &ctx.peers {
        match fetch(ctx, p) {
            St::Ok(inner) => {
                ok += 1;
                let node = wire::json_field_raw(&inner, "node").unwrap_or("");
                let g = |k: &str| wire::json_field_str(node, k).unwrap_or_else(|| "?".into());
                let ls = wire::json_field_raw(node, "log_sharing").unwrap_or("?");
                println!("{:<12} {:<22} {:<9} {:<40} {:<12} {:<11} verified (HMAC-SHA256)", p.host, g("roles"), g("engine"), g("current_model"), g("remote_admin"), ls);
                println!("{:<12} {}", p.host, live_line(wire::json_field_raw(&inner, "live")));
            }
            St::Offline => { off += 1; println!("{:<12} OFFLINE: no answer on {}", p.host, p.http.map(|a| a.to_string()).unwrap_or_else(|| "-".into())); }
            St::BadSig => { bad += 1; println!("{:<12} BAD SIGNATURE: status ignored", p.host); }
        }
    }
    println!("FLEET_STATUS nodes={} verified={ok} offline={off} bad_signature={bad}", ctx.peers.len());
    if ok == ctx.peers.len() { 0 } else { 1 }
}

fn fit(ctx: &Ctx) -> i32 {
    let mut jsons = Vec::new();
    let mut missing = Vec::new();
    for p in &ctx.peers {
        match fetch(ctx, p) {
            St::Ok(inner) => match wire::json_field_raw(&inner, "fit") { Some(f) if f.starts_with('{') => jsons.push(f.to_string()), _ => missing.push(format!("{} (no fit report)", p.host)) },
            St::Offline => missing.push(format!("{} (OFFLINE)", p.host)),
            St::BadSig => missing.push(format!("{} (BAD SIGNATURE)", p.host)),
        }
    }
    let Some(m) = SwarmFitMatrix::from_report_jsons(&jsons) else { println!("no fit reports could be read: {}", missing.join(", ")); return 1; };
    println!("SwarmHUD fleet fit matrix: ADVISORY ONLY (never changes the default model or the locked S3 settings)");
    println!("memory figures: estimate (S3-calibrated, 32K context); speeds: measured by SwarmHUD itself, else \"not measured\"");
    print!("{:<12}", "NODE");
    for md in &m.models { print!(" | {md:<38}"); }
    println!();
    for (r, n) in m.nodes.iter().enumerate() {
        print!("{n:<12}");
        for c in &m.cells[r] {
            let s = match c {
                None => "- (not listed on this node)".to_string(),
                Some(c) => format!("{} (estimate), {}", c.level.as_str(), c.measured_tok_s.map(|t| format!("{t:.1} tok/s measured")).unwrap_or_else(|| "not measured".into())),
            };
            print!(" | {s:<38}");
        }
        println!();
    }
    for x in &missing { println!("missing: {x}"); }
    println!("MATRIX_JSON {}", m.to_json());
    if missing.is_empty() { 0 } else { 1 }
}

/// S10 pass 15: [y/n] confirmation accepts only "y" or "Y" after trimming surrounding whitespace.
fn proceed_yes(line: &str) -> bool { matches!(line.trim(), "y" | "Y") }

fn command(ctx: &Ctx, node: &str, a: Action) -> R<i32> {
    let dst = normalize_host(node);
    let p = ctx.peers.iter().find(|p| p.host == dst).ok_or((3, format!("{dst} is not in the peer table: nothing sent")))?;
    let boot = match fetch(ctx, p) {
        St::Ok(inner) => wire::json_field_str(&inner, "boot").and_then(|b| u64::from_str_radix(&b, 16).ok()).ok_or((3, format!("{dst} status has no boot id: nothing sent")))?,
        St::BadSig => return Err((3, format!("{dst} status signature did not verify: nothing sent"))),
        St::Offline => {
            println!("OFFLINE: {dst} did not answer on any address; nothing sent, nothing queued");
            println!("OUTCOME_JSON {{\"outcome\":\"offline\",\"counter\":0,\"queued\":false}}");
            return Ok(7);
        }
    };
    let phrase = a.phrase(&dst);
    let typed = match &phrase {
        None => None,
        Some(ph) => {
            println!("This sends a signed {} to {dst} (it must be remote_admin=manage there).", a.name());
            if a.needs_target_confirm() { println!("note: {dst} refuses role changes while its HUD owns the terminal (target confirmation)."); }
            print!("Proceed? [y/n] ");
            let _ = io::stdout().flush();
            let mut line = String::new();
            let _ = io::stdin().lock().read_line(&mut line);
            // S10 pass 15: only an exact trimmed "y" or "Y" proceeds; "yes", empty, "n" or anything else refuses.
            if !proceed_yes(&line) { println!("REFUSED HERE: not confirmed (answer y to proceed); nothing sent"); return Ok(4); }
            // The signed command still carries the protocol phrase the target verifies; the user no longer types it.
            Some(ph.clone())
        }
    };
    let mut b = [0u8; 8];
    os_random(&mut b).map_err(setup)?;
    let names: Vec<&str> = ctx.peers.iter().map(|p| p.host.as_str()).collect();
    let mut cmdr = Commander::new(&ctx.me, u64::from_be_bytes(b) | 1, ctx.key, &names);
    let sc = match cmdr.issue(&dst, boot, a, typed.as_deref(), now_ms(), 30_000) {
        Ok(sc) => sc,
        Err(e) => { println!("REFUSED HERE: {e:?}; nothing sent"); return Ok(4); }
    };
    let engine = matches!(sc.command.action, Action::StartEngine | Action::StopEngine);
    let mut net = UdpLanes { timeout_ms: if engine { ctx.timeout.max(ENGINE_TIMEOUT_MS) } else { ctx.timeout }, ..UdpLanes::default() };
    net.addrs.insert(dst.clone(), p.lanes);
    cmdr.last_cached = false;
    let o = cmdr.send(&mut net, &sc, now_ms());
    let j = wire::outcome_json(&o, sc.command.counter, cmdr.last_cached);
    let code = match &o {
        Outcome::Confirmed { receipt, link } => {
            println!("RECEIPT verified (HMAC-SHA256) from {dst}: status={} receipt={} link={}{}", receipt.status, receipt.receipt_id, link.as_str(), if cmdr.last_cached { " (cached)" } else { "" });
            if matches!(sc.command.action, Action::Logs { .. }) {
                println!("redacted log tail from {dst}:");
                for l in receipt.result.lines() { println!("  {l}"); }
            } else {
                println!("result: {}", receipt.result);
                if receipt.result.contains("wiring=unconfigured") { engine_help(&dst); }
            }
            0
        }
        Outcome::Refused { status, reason, link } => {
            println!("REFUSED by {dst}: status={status} reason={reason} link={}", link.as_str());
            if reason.contains("wiring=unconfigured") { engine_help(&dst); }
            5
        }
        Outcome::Unknown { target_status } => {
            println!("UNKNOWN: no signed receipt from {dst} on any link; the command may or may not have run (not queued). Check: swarmhud fleet status");
            if let Some(s) = target_status { println!("target status read afterwards: {s}"); }
            6
        }
        Outcome::Offline => { println!("OFFLINE: {dst} unreachable on every link; nothing sent, nothing queued"); 7 }
    };
    println!("OUTCOME_JSON {j}");
    Ok(code)
}



/// Public entry point for swarmhud-s10-net fleet-telemetry (compact verified JSON for HUD multi-view).
pub fn fleet_telemetry_main(args: &[String]) -> i32 {
    let mut full = Vec::with_capacity(args.len() + 1);
    let mut i = 0usize;
    let mut sub = Vec::new();
    while i < args.len() {
        match args[i].as_str() {
            "--peers" | "--keychain" | "--swarm" | "--as" | "--timeout-ms" => {
                full.push(args[i].clone());
                if let Some(v) = args.get(i + 1) { full.push(v.clone()); }
                i += 2;
            }
            _ => {
                sub.push(args[i].clone());
                i += 1;
            }
        }
    }
    full.push("fleet-telemetry".into());
    full.extend(sub);
    main(&full)
}

fn fetch_with_link(ctx: &Ctx, p: &Peer) -> (St, &'static str) {
    let mut labeled: Vec<(&'static str, SocketAddr)> = Vec::new();
    if p.host == ctx.me {
        let port = p.http.map(|a| a.port()).unwrap_or(18453);
        labeled.push(("LOCAL", SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port))));
    }
    for (lbl, sa) in peer_chat_endpoints(p) {
        if !labeled.iter().any(|(_, a)| *a == sa) {
            labeled.push((lbl, sa));
        }
    }
    let per_try_ms = ctx.timeout.clamp(200, 350);
    for (lbl, a) in labeled {
        let body = wire::http_status(a, per_try_ms);
        if body.is_empty() { continue; }
        return match wire::verified_status(&body, &ctx.key) {
            Some(inner) => (St::Ok(inner), lbl),
            None => (St::BadSig, lbl),
        };
    }
    (St::Offline, "OFFLINE")
}

fn fleet_telemetry_json(ctx: &Ctx) -> i32 {
    let results: Vec<String> = std::thread::scope(|s| {
        let handles: Vec<_> = ctx.peers.iter().map(|p| {
            s.spawn(move || {
                let (st, link_lbl) = fetch_with_link(ctx, p);
                match st {
                    St::Ok(inner) => {
                        let node = wire::json_field_raw(&inner, "node").unwrap_or(&inner);
                        let g = |k: &str| wire::json_field_str(node, k).unwrap_or_default();
                        let tel = wire::parse_status_telemetry(node);
                        let live_link = wire::json_field_raw(&inner, "live")
                            .and_then(|l| wire::json_field_str(l, "link"))
                            .filter(|s| !s.is_empty() && s != "-")
                            .unwrap_or_else(|| link_lbl.to_string());
                        let eff_link = if p.host == ctx.me { live_link } else { link_lbl.to_string() };
                        let mut row = format!(
                            "{{\"host\":{},\"roles\":{},\"engine\":{},\"current_model\":{},\"link\":{},\"online\":true,\"verified\":true",
                            swarmhud_fit::json_str(&p.host),
                            swarmhud_fit::json_str(&g("roles")),
                            swarmhud_fit::json_str(&g("engine")),
                            swarmhud_fit::json_str(&g("current_model")),
                            swarmhud_fit::json_str(&eff_link),
                        );
                        row.push_str(&tel.to_json_fields());
                        row.push('}');
                        row
                    }
                    St::BadSig => format!(
                        "{{\"host\":{},\"roles\":\"\",\"engine\":\"unknown\",\"current_model\":\"\",\"link\":{},\"online\":true,\"verified\":false,\"gpu_util_pct\":0.0,\"active_requests\":0,\"active_flow\":null}}",
                        swarmhud_fit::json_str(&p.host),
                        swarmhud_fit::json_str(link_lbl),
                    ),
                    St::Offline => format!(
                        "{{\"host\":{},\"roles\":\"\",\"engine\":\"offline\",\"current_model\":\"\",\"link\":\"OFFLINE\",\"online\":false,\"verified\":false,\"gpu_util_pct\":0.0,\"active_requests\":0,\"active_flow\":null}}",
                        swarmhud_fit::json_str(&p.host),
                    ),
                }
            })
        }).collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    println!("{{\"self\":{},\"nodes\":[{}]}}", swarmhud_fit::json_str(&ctx.me), results.join(","));
    0
}

/// Public entry point for `swarmhud-s10-net route-chat ...` (delegates to fleet_cli with "route-chat").
pub fn route_chat_main(args: &[String]) -> i32 {
    let mut full = Vec::with_capacity(args.len() + 1);
    let mut i = 0usize;
    // Lift global fleet flags (--peers, --keychain, --swarm, --as, --timeout-ms) before "route-chat".
    let mut sub = Vec::new();
    while i < args.len() {
        match args[i].as_str() {
            "--peers" | "--keychain" | "--swarm" | "--as" | "--timeout-ms" => {
                full.push(args[i].clone());
                if let Some(v) = args.get(i + 1) { full.push(v.clone()); }
                i += 2;
            }
            _ => {
                sub.push(args[i].clone());
                i += 1;
            }
        }
    }
    full.push("route-chat".into());
    full.extend(sub);
    main(&full)
}

/// Ordered (link_label, http_addr) candidates for a peer preferring TB -> ETH -> WIFI.
fn peer_chat_endpoints(p: &Peer) -> Vec<(&'static str, SocketAddr)> {
    let http_port = p.http.map(|a| a.port()).unwrap_or(18453);
    let mut out: Vec<(&'static str, SocketAddr)> = Vec::new();
    let labels = ["TB", "ETH", "WIFI"];
    for (idx, lbl) in labels.iter().enumerate() {
        if let Some(lane_addr) = p.lanes[idx] {
            let cand = SocketAddr::new(lane_addr.ip(), http_port);
            if !out.iter().any(|(_, a)| *a == cand) {
                out.push((*lbl, cand));
            }
        }
    }
    if let Some(h) = p.http {
        if !out.iter().any(|(_, a)| *a == h) {
            out.push(("WIFI", h));
        }
    }
    out
}

fn route_chat(ctx: &Ctx, target_peer: Option<&str>, prompt: &str, max_tokens: u32, enable_thinking: bool) -> i32 {
    let want = target_peer.map(normalize_host);
    let mut cands: Vec<(&Peer, &'static str, SocketAddr)> = Vec::new();
    // Strict link priority across peers: TB (0) -> ETH (1) -> WIFI (2).
    for link_want in ["TB", "ETH", "WIFI"] {
        for p in &ctx.peers {
            if p.host == ctx.me { continue; }
            if let Some(ref w) = want {
                if p.host != *w { continue; }
            }
            for (lbl, addr) in peer_chat_endpoints(p) {
                if lbl == link_want {
                    cands.push((p, lbl, addr));
                }
            }
        }
    }
    if cands.is_empty() {
        match want {
            Some(w) => eprintln!("route-chat: peer '{w}' not found in peer table"),
            None => eprintln!("route-chat: no remote peers enrolled"),
        }
        return 1;
    }
    let mut last_err = String::from("no healthy verified peer with running MLX engine");
    let mut tried_hosts = std::collections::BTreeSet::new();
    for (p, link_lbl, addr) in cands {
        if tried_hosts.contains(&p.host) { continue; }
        let raw_st = wire::http_status(addr, ctx.timeout.max(300));
        let Some(inner) = wire::verified_status(&raw_st, &ctx.key) else {
            last_err = format!("{} ({link_lbl}): status unreachable or HMAC verification failed", p.host);
            continue;
        };
        if wire::json_field_str(&inner, "engine").as_deref() != Some("running") {
            last_err = format!("{} ({link_lbl}): remote engine not running", p.host);
            continue;
        }
        match wire::http_post_chat_with_link(addr, &ctx.key, &ctx.me, now_ms(), prompt, max_tokens, enable_thinking, link_lbl, ctx.timeout.max(5_000)) {
            Ok((200, body)) => {
                let mut model = wire::json_unescape_field(&body, "model").unwrap_or_default();
                if wire::is_placeholder_model(&model) {
                    // Older/placeholder reply: use the model the verified peer advertises in /swarm/status.
                    model = wire::json_unescape_field(&inner, "current_model")
                        .filter(|m| !wire::is_placeholder_model(m))
                        .unwrap_or_else(|| "MLX".into());
                }
                let reply = wire::json_unescape_field(&body, "reply").unwrap_or_default();
                let peer_name = wire::json_unescape_field(&body, "peer").unwrap_or_else(|| p.host.clone());
                println!(
                    "{{\"peer\":{},\"link\":{},\"model\":{},\"reply\":{}}}",
                    swarmhud_fit::json_str(&peer_name),
                    swarmhud_fit::json_str(link_lbl),
                    swarmhud_fit::json_str(&model),
                    swarmhud_fit::json_str(&reply),
                );
                return 0;
            }
            Ok((code, body)) => {
                tried_hosts.insert(p.host.clone());
                last_err = format!("{} ({link_lbl}): HTTP {code} {body}", p.host);
            }
            Err(e) => {
                last_err = format!("{} ({link_lbl}): {e}", p.host);
            }
        }
    }
    eprintln!("route-chat: {last_err}");
    1
}

#[cfg(test)]
mod p13_fallback_tests {
    use super::{Ctx, Peer, St, fetch, http_candidates};
    use crate::wire;
    use std::collections::BTreeSet;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    #[test]
    fn http_candidates_dedups_and_orders_tb_eth_wifi_and_self_loopback() {
        let p = Peer {
            host: "airclient".into(),
            lanes: [
                Some("198.51.100.3:18450".parse().unwrap()),
                Some("198.51.100.11:18451".parse().unwrap()),
                Some("192.0.2.45:18452".parse().unwrap()),
            ],
            http: Some("198.51.100.3:18453".parse().unwrap()),
        };
        let remote = http_candidates("alphapro", &p);
        assert_eq!(remote, vec![
            "198.51.100.3:18453".parse::<SocketAddr>().unwrap(),
            "198.51.100.11:18453".parse::<SocketAddr>().unwrap(),
            "192.0.2.45:18453".parse::<SocketAddr>().unwrap(),
        ]);
        let local = http_candidates("airclient", &p);
        assert_eq!(local.last().copied(), Some("127.0.0.1:18453".parse::<SocketAddr>().unwrap()));
    }

    #[test]
    fn fetch_falls_back_from_unreachable_primary_to_reachable_fallback_and_verifies_hmac() {
        let key = [0x42u8; 32];
        let inner = r#"{"boot":"1","node":{"roles":"Owner","engine":"stopped","current_model":"m","remote_admin":"manage","log_sharing":true}}"#;
        let signed = wire::signed_status_body(&key, inner);
        let l = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
        let port = l.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let st = stop.clone();
        let body = Arc::new(Mutex::new(signed));
        let allowed = Arc::new(BTreeSet::<IpAddr>::new());
        let h = std::thread::spawn(move || { let _ = swarmhud_heal::status_http::serve_allowed(l, allowed, body, st); });

        // Primary HTTP + TB4 lane point at unreachable TEST-NET 192.0.2.1; Wi-Fi fallback lane points at reachable 127.0.0.1.
        let p = Peer {
            host: "airhub".into(),
            lanes: [
                Some(SocketAddr::from(([192, 0, 2, 1], 18450))),
                None,
                Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 18452))),
            ],
            http: Some(SocketAddr::from(([192, 0, 2, 1], port))),
        };
        let ctx = Ctx { me: "airclient".into(), peers: vec![], key, timeout: 250 };
        let res = fetch(&ctx, &p);
        stop.store(true, Ordering::Relaxed);
        let _ = h.join();
        match res {
            St::Ok(got) => assert_eq!(got, inner),
            St::Offline => panic!("fetch failed to fall back from unreachable primary to reachable Wi-Fi lane"),
            St::BadSig => panic!("fetch returned BadSig on valid HMAC-SHA256 status"),
        }
    }
}

#[cfg(test)]
mod p9_live_tests {
    use super::{live_line, live_state};
    fn snap(mode: &str, sh: &str, mr: &str, h: &str) -> String {
        format!("{{\"mode\":\"{mode}\",\"host\":\"airclient\",\"roles\":\"Owner\",\"self_heal\":\"{sh}\",\"missing_roles\":[{mr}],\"health\":\"{h}\",\"link\":\"ETH\",\"peers_alive\":[\"airhub\", \"alphapro\"],\"engine_port\":18430,\"engine_up\":true,\"heals\":1,\"last_event\":\"x\",\"hb_ms\":50,\"dead_ms\":200,\"failback_ms\":1000}}")
    }
    #[test]
    fn fleet_status_reports_every_live_state() {
        assert_eq!(live_state(&snap("swarm", "ready", "", "HEALTHY")), "STEADY");
        assert_eq!(live_state(&snap("swarm", "n/a", "", "")), "STEADY");
        assert_eq!(live_state(&snap("swarm", "ready", "", "PATCHING")), "PATCHING");
        assert_eq!(live_state(&snap("swarm", "ready", "", "HEALED")), "HEALED");
        assert_eq!(live_state(&snap("swarm", "ready", "", "FAULT")), "FAULT");
        assert_eq!(live_state(&snap("swarm", "held", "\"Doctor\"", "FAULT")), "FAULT + HOLD: NO DOCTOR");
        assert_eq!(live_state(&snap("swarm", "held", "\"Witness\"", "FAULT")), "FAULT + HOLD: NO WITNESS");
        assert_eq!(live_state(&snap("swarm", "held", "\"Doctor\", \"Witness\"", "HEALTHY")), "HOLD: NO DOCTOR OR WITNESS");
        assert_eq!(live_state(&snap("local", "unavailable", "", "")), "SELF-HEAL UNAVAILABLE (engine_cmd unset)");
        let l = live_line(Some(&snap("local", "unavailable", "", "")));
        assert!(l.contains("self_heal=unavailable") && l.contains("mode=local") && l.contains("peers_alive=2") && l.contains("health=-"), "{l}");
        assert!(live_line(None).contains("state=UNKNOWN"));
    }
}

#[cfg(test)]
mod p15_confirm_tests {
    use super::proceed_yes;
    #[test]
    fn yn_confirmation_accepts_only_y_or_capital_y() {
        for ok in ["y\n", "Y\n", " y \r\n", "Y"] { assert!(proceed_yes(ok), "{ok:?}"); }
        for no in ["yes\n", "YES\n", "\n", "", "n\n", "N\n", "no\n", "yy\n", "START SWARMHUD ENGINE ON AIRCLIENT\n", "y n\n"] {
            assert!(!proceed_yes(no), "{no:?}");
        }
    }
    #[test]
    fn no_long_typed_phrase_prompt_in_s10_cli() {
        let src = include_str!("fleet_cli.rs");
        let needle = concat!("Type ", "exactly");
        assert!(!src.contains(needle), "fleet_cli.rs still has a long typed confirmation prompt");
        assert!(src.contains("Proceed? [y/n]"));
    }
}
