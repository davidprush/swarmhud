//! S10 command-line and node hooks. The swarmhud binary itself never reads the swarm key: `swarmhud fleet ...` runs
//! the sibling `swarmhud-s10-net fleet ...` (the one S10 binary that reads it, as the S8/S9 node binary did), and the
//! interactive HUD starts the sibling `swarmhud-s10-net serve` as its child for as long as the HUD runs (no launchd).
//! The child exits by itself when keys or the peer table are not provisioned, and when the HUD exits.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

/// swarmhud-s10-net next to this (symlink-resolved) swarmhud, if S10 is installed.
pub fn sibling() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let p = exe.parent()?.join("swarmhud-s10-net");
    p.is_file().then_some(p)
}

/// Entry point for `swarmhud fleet ARGS`; returns the process exit code.
pub fn main(args: &[String]) -> i32 {
    let Some(node) = sibling() else {
        eprintln!("swarmhud fleet: swarmhud-s10-net is not next to this swarmhud (SwarmHUD S10 is not installed): nothing sent");
        return 3;
    };
    match Command::new(&node).arg("fleet").args(args).status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => { eprintln!("swarmhud fleet: could not run {}: {e}", node.display()); 3 }
    }
}

/// The S10 node child of the interactive HUD (killed when this guard drops; it also exits when its parent is gone).
pub struct NodeChild(Option<Child>);

impl Drop for NodeChild {
    fn drop(&mut self) {
        if let Some(c) = &mut self.0 {
            let _ = c.kill();
            let _ = c.wait();
            // S10 pass 6: the killed node cannot remove its live S9 snapshot; the HUD removes it (plain file, no S10 code).
            // Pass 9 (Option C): the HUD never reads this file; only `swarmhud fleet status` reports live state.
            let p = std::env::var_os("SWARMHUD_S10_LIVE").map(std::path::PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config/swarmhud/s10-live-state.json")));
            if let Some(p) = p { let _ = std::fs::remove_file(p); }
        }
    }
}

/// Start `swarmhud-s10-net serve` with no terminal access (stdin/stdout/stderr null), so the HUD stays byte-identical.
pub fn spawn_node() -> NodeChild {
    NodeChild(sibling().and_then(|p| Command::new(p).arg("serve").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()))
}

/// Parse swarmhud-s10-net fleet status stdout into compact, non-clipping inspector lines (<= 78 chars each).
pub fn format_fleet_inspector_lines(raw_stdout: &str) -> Vec<String> {
    struct NodeRow {
        host: String,
        role: String,
        engine: String,
        admin: String,
        sig_ok: bool,
        offline: bool,
        bad_sig: bool,
        link: String,
        peers_alive: String,
        heals: String,
    }
    let mut nodes: Vec<NodeRow> = Vec::new();
    for line in raw_stdout.lines() {
        let l = line.trim();
        if l.is_empty()
            || l.starts_with("SwarmHUD ")
            || l.starts_with("HOST ")
            || l.starts_with("NODE ")
            || l.starts_with("FLEET_STATUS")
        {
            continue;
        }
        let toks: Vec<&str> = l.split_whitespace().collect();
        if toks.len() < 2 { continue; }
        let host = toks[0];
        if toks[1] == "LIVE" {
            let mut link = "-".to_string();
            let mut peers = "?".to_string();
            let mut heals = "0".to_string();
            for t in &toks[2..] {
                if let Some(v) = t.strip_prefix("link=") { link = v.to_string(); }
                else if let Some(v) = t.strip_prefix("peers_alive=") { peers = v.to_string(); }
                else if let Some(v) = t.strip_prefix("heals=") { heals = v.to_string(); }
            }
            if let Some(last) = nodes.iter_mut().rev().find(|n| n.host == host) {
                last.link = link;
                last.peers_alive = peers;
                last.heals = heals;
            }
        } else if l.contains("OFFLINE") {
            nodes.push(NodeRow {
                host: host.into(), role: "-".into(), engine: "stopped".into(), admin: "-".into(),
                sig_ok: false, offline: true, bad_sig: false,
                link: "DOWN".into(), peers_alive: "0".into(), heals: "0".into(),
            });
        } else if l.contains("BAD SIGNATURE") {
            nodes.push(NodeRow {
                host: host.into(), role: "-".into(), engine: "-".into(), admin: "-".into(),
                sig_ok: false, offline: false, bad_sig: true,
                link: "-".into(), peers_alive: "0".into(), heals: "0".into(),
            });
        } else if toks.len() >= 6 {
            nodes.push(NodeRow {
                host: host.into(),
                role: toks[1].into(),
                engine: toks[2].into(),
                admin: toks[4].into(),
                sig_ok: l.contains("verified"),
                offline: false,
                bad_sig: false,
                link: "-".into(),
                peers_alive: "-".into(),
                heals: "0".into(),
            });
        }
    }
    if nodes.is_empty() {
        return vec!["  (no enrolled nodes answered)".into()];
    }
    nodes.into_iter().map(|n| {
        if n.offline {
            format!("  {:<10} OFFLINE (no answer)", n.host)
        } else if n.bad_sig {
            format!("  {:<10} BAD SIGNATURE (ignored)", n.host)
        } else {
            let sig = if n.sig_ok { "verified" } else { "unverified" };
            format!(
                "  {:<10} {:<7} eng:{:<7} {:<6} {:<4} p={} h={} {}",
                n.host, n.role, n.engine, n.admin, n.link, n.peers_alive, n.heals, sig
            )
        }
    }).collect()
}

/// Run sibling swarmhud-s10-net fleet status and return compact inspector lines for the Settings modal.
pub fn fleet_status_lines() -> Vec<String> {
    let Some(node) = sibling() else {
        return vec!["  swarmhud-s10-net not installed beside swarmhud".into()];
    };
    let Ok(out) = Command::new(&node)
        .args(["fleet", "status"])
        .stdin(Stdio::null())
        .output()
    else {
        return vec!["  could not run swarmhud-s10-net fleet status".into()];
    };
    let text = String::from_utf8_lossy(&out.stdout);
    format_fleet_inspector_lines(&text)
}

/// Run sibling swarmhud-s10-net fleet role <node> <role> after the TUI modal confirmed Proceed? [y/n].
pub fn fleet_set_role(node: &str, role: &str) -> Result<String, String> {
    let Some(bin) = sibling() else {
        return Err("swarmhud-s10-net not found beside swarmhud".into());
    };
    let mut child = Command::new(&bin)
        .args(["fleet", "role", node, role])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn swarmhud-s10-net: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(b"y\n");
    }
    let out = child.wait_with_output().map_err(|e| format!("wait swarmhud-s10-net: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if out.status.success() {
        let line = stdout.lines().find(|l| l.contains("RECEIPT") || l.contains("result:")).unwrap_or("ok");
        Ok(format!("{node} role->{role}: {}", line.trim()))
    } else {
        let err = stdout.lines().find(|l| l.contains("REFUSED") || l.contains("OFFLINE") || l.contains("STOP")).unwrap_or("failed");
        Err(format!("{node} role->{role}: {}", err.trim()))
    }
}

/// Run sibling swarmhud-s10-net fleet admin <node> <read|manage> after the TUI modal confirmed Proceed? [y/n].
pub fn fleet_set_admin(node: &str, level: &str) -> Result<String, String> {
    let Some(bin) = sibling() else {
        return Err("swarmhud-s10-net not found beside swarmhud".into());
    };
    let mut child = Command::new(&bin)
        .args(["fleet", "admin", node, level])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn swarmhud-s10-net: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(b"y\n");
    }
    let out = child.wait_with_output().map_err(|e| format!("wait swarmhud-s10-net: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if out.status.success() {
        let line = stdout.lines().find(|l| l.contains("RECEIPT")).unwrap_or("ok");
        Ok(format!("{node} admin->{level}: {}", line.trim()))
    } else {
        let err = stdout.lines().find(|l| l.contains("REFUSED") || l.contains("OFFLINE") || l.contains("STOP")).unwrap_or("failed");
        Err(format!("{node} admin->{level}: {}", err.trim()))
    }
}

/// Run sibling swarmhud-s10-net fleet <op> <node> after the TUI modal confirmed Proceed? [y/n].
pub fn fleet_node_engine(op: &str, node: &str) -> Result<String, String> {
    let Some(bin) = sibling() else {
        return Err("swarmhud-s10-net not found beside swarmhud".into());
    };
    let mut child = Command::new(&bin)
        .args(["fleet", op, node])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn swarmhud-s10-net: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(b"y
");
    }
    let out = child.wait_with_output().map_err(|e| format!("wait swarmhud-s10-net: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if out.status.success() {
        let line = stdout.lines().find(|l| l.contains("RECEIPT") || l.contains("result:")).unwrap_or("ok");
        Ok(format!("{node} {op}: {}", line.trim()))
    } else {
        let err = stdout.lines().find(|l| l.contains("REFUSED") || l.contains("OFFLINE") || l.contains("STOP")).unwrap_or("failed");
        Err(format!("{node} {op}: {}", err.trim()))
    }
}

/// Run sibling swarmhud-s10-net fleet logs <node> 12 and return redacted log lines for the Settings modal.
pub fn fleet_logs_lines(node: &str) -> Vec<String> {
    let Some(bin) = sibling() else {
        return vec!["  swarmhud-s10-net not installed beside swarmhud".into()];
    };
    let Ok(out) = Command::new(&bin)
        .args(["fleet", "logs", node, "12"])
        .stdin(Stdio::null())
        .output()
    else {
        return vec![format!("  could not fetch logs from {node}")];
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut rows = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with("OUTCOME_JSON") { continue; }
        rows.push(format!("  {l}"));
    }
    if rows.is_empty() {
        rows.push(format!("  (no log lines returned from {node})"));
    }
    rows
}

/// Run sibling swarmhud-s10-net fleet fit (llmfit-style Model-Fit Advisor) and return compact rows for the modal.
pub fn fleet_fit_lines() -> Vec<String> {
    let Some(bin) = sibling() else {
        return vec!["  swarmhud-s10-net not installed beside swarmhud".into()];
    };
    let Ok(out) = Command::new(&bin)
        .args(["fleet", "fit"])
        .stdin(Stdio::null())
        .output()
    else {
        return vec!["  could not run swarmhud-s10-net fleet fit".into()];
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut rows = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with("MATRIX_JSON") { continue; }
        rows.push(format!("  {l}"));
    }
    if rows.is_empty() {
        rows.push("  (no fit reports available)".into());
    }
    rows
}

#[cfg(test)]
mod p17_inspector_tests {
    use super::*;

    #[test]
    fn format_fleet_inspector_lines_compact_and_non_clipping() {
        let sample = "SwarmHUD fleet status (signed /swarm/status, read-only; asked from node-c)
HOST         ROLES                  ENGINE    MODEL                                    REMOTE_ADMIN LOG_SHARING SIGNATURE
node-a       Doctor                 running   Qwen3.5-4B-MLX-4bit                      read         false       verified (HMAC-SHA256)
node-a       LIVE state=STEADY self_heal=ready health=HEALTHY mode=cluster link=WIFI peers_alive=2 heals=0
node-b       Witness                running   Qwen3.5-4B-MLX-4bit                      read         false       verified (HMAC-SHA256)
node-b       LIVE state=STEADY self_heal=ready health=HEALTHY mode=cluster link=WIFI peers_alive=2 heals=0
node-c       Owner                  running   Qwen3.5-4B-MLX-4bit                      manage       true        verified (HMAC-SHA256)
node-c       LIVE state=STEADY self_heal=ready health=HEALTHY mode=cluster link=WIFI peers_alive=2 heals=0
FLEET_STATUS nodes=3 verified=3 offline=0 bad_signature=0
";
        let rows = format_fleet_inspector_lines(sample);
        assert_eq!(rows.len(), 3, "{rows:?}");
        for r in &rows {
            assert!(r.chars().count() <= 78, "row too wide ({} chars): {r}", r.chars().count());
            assert!(r.contains("eng:running"), "{r}");
            assert!(r.contains("p=2 h=0"), "{r}");
            assert!(r.contains("verified"), "{r}");
        }
    }
}

/// Parsed reply from a peer's HMAC-SHA256 authenticated POST /v1/chat endpoint via swarmhud-s10-net.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerChatReply {
    /// Serving peer host name.
    pub peer: String,
    /// Link used (TB, ETH, or WIFI).
    pub link: String,
    /// Remote model name.
    pub model: String,
    /// Assistant reply text.
    pub reply: String,
}

fn json_unescape_str(j: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":");
    let i = j.find(&pat)? + pat.len();
    let rest = j[i..].trim_start().strip_prefix('"')?;
    let mut out = String::new();
    let mut idx = 0;
    let bytes = rest.as_bytes();
    while idx < bytes.len() {
        let ch = rest[idx..].chars().next()?;
        idx += ch.len_utf8();
        if ch == '"' {
            return Some(out);
        }
        if ch == '\\' {
            let esc = rest[idx..].chars().next()?;
            idx += esc.len_utf8();
            match esc {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                other => out.push(other),
            }
        } else {
            out.push(ch);
        }
    }
    None
}

/// Parse the JSON stdout of `swarmhud-s10-net route-chat`.
pub fn parse_peer_chat_json(raw: &str) -> Option<PeerChatReply> {
    Some(PeerChatReply {
        peer: json_unescape_str(raw, "peer")?,
        link: json_unescape_str(raw, "link").unwrap_or_else(|| "SWARM".into()),
        model: json_unescape_str(raw, "model").unwrap_or_else(|| "MLX".into()),
        reply: json_unescape_str(raw, "reply")?,
    })
}

/// Route a chat prompt to a verified S10 peer via the sibling `swarmhud-s10-net route-chat` subprocess.
/// Preserves `app_depends_on_s10_crates=0`: all Keychain access and HMAC-SHA256 signing stay in swarmhud-s10-net.
pub fn route_chat_via_s10(prompt: &str, peer: Option<&str>, enable_thinking: bool) -> Result<PeerChatReply, String> {
    let Some(node) = sibling() else {
        return Err("swarmhud-s10-net not found next to swarmhud".into());
    };
    let mut cmd = Command::new(&node);
    cmd.arg("route-chat");
    if let Some(p) = peer {
        cmd.args(["--peer", p]);
    }
    if enable_thinking {
        cmd.arg("--thinking");
    }
    cmd.args(["--prompt", prompt]);
    let out = cmd.output().map_err(|e| format!("failed to run swarmhud-s10-net route-chat: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { "peer chat routing failed".into() } else { err });
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_peer_chat_json(&stdout).ok_or_else(|| format!("malformed route-chat response: {}", stdout.trim()))
}

/// True when a peer reply's model is missing, empty, or mlx_lm.server's "default_model" placeholder.
pub fn is_placeholder_model(m: &str) -> bool {
    let t = m.trim();
    t.is_empty() || t.eq_ignore_ascii_case("default_model")
}

/// Short HUD chat-tag model name for a remote reply: "mlx-community/Qwen3.5-4B-MLX-4bit" -> "Qwen3.5-4B";
/// empty or "default_model" -> "MLX".
pub fn short_model_label(m: &str) -> String {
    if is_placeholder_model(m) {
        return "MLX".into();
    }
    let mut base = m.trim().trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string();
    loop {
        let lower = base.to_ascii_lowercase();
        let mut cut = None;
        for suf in ["-mlx", "-4bit", "-8bit", "-6bit", "-5bit", "-3bit", "-2bit", "-bf16", "-fp16", "-fp8", "-q4", "-q8", "-dwq"] {
            if lower.len() > suf.len() && lower.ends_with(suf) {
                cut = Some(suf.len());
                break;
            }
        }
        match cut {
            Some(n) => base.truncate(base.len() - n),
            None => break,
        }
    }
    let base = base.trim_matches('-').to_string();
    if base.is_empty() || is_placeholder_model(&base) { "MLX".into() } else { base }
}

#[cfg(test)]
mod p20_reply_tests {
    use super::*;

    #[test]
    fn short_model_label_substitutes_placeholder_and_strips_org_and_quant_suffixes() {
        assert_eq!(short_model_label("default_model"), "MLX");
        assert_eq!(short_model_label("DEFAULT_MODEL"), "MLX");
        assert_eq!(short_model_label(""), "MLX");
        assert_eq!(short_model_label("   "), "MLX");
        assert_eq!(short_model_label("mlx-community/Qwen3.5-4B-MLX-4bit"), "Qwen3.5-4B");
        assert_eq!(short_model_label("Qwen3.5-4B-MLX-4bit"), "Qwen3.5-4B");
        assert_eq!(short_model_label("mlx-community/Qwen3.5-9B-MLX-8bit"), "Qwen3.5-9B");
        assert_eq!(short_model_label("Qwen3.5-4B"), "Qwen3.5-4B");
        assert_eq!(short_model_label("MLX"), "MLX");
    }

    #[test]
    fn parse_peer_chat_json_preserves_newlines_and_model() {
        let reply = "Here are the options:\n\n1. First item\n2. Second item\n\n#### Linux\nDone \"quoted\" \\ end";
        let raw = format!(
            "{{\"peer\":\"peer-b\",\"link\":\"TB\",\"model\":\"mlx-community/Qwen3.5-4B-MLX-4bit\",\"reply\":{}}}\n",
            swarmhud_proto_quote(reply)
        );
        let pr = parse_peer_chat_json(&raw).expect("parsed");
        assert_eq!(pr.reply, reply);
        assert_eq!(pr.reply.matches('\n').count(), 6);
        assert_eq!(short_model_label(&pr.model), "Qwen3.5-4B");
        let dm = raw.replace("mlx-community/Qwen3.5-4B-MLX-4bit", "default_model");
        assert_eq!(short_model_label(&parse_peer_chat_json(&dm).unwrap().model), "MLX");
    }

    fn swarmhud_proto_quote(s: &str) -> String {
        let mut o = String::from("\"");
        for c in s.chars() {
            match c {
                '"' => o.push_str("\\\""),
                '\\' => o.push_str("\\\\"),
                '\n' => o.push_str("\\n"),
                c => o.push(c),
            }
        }
        o.push('"');
        o
    }
}


/// Pass 21: extract a JSON raw scalar value for "key":VALUE (number/bool/null).
fn json_raw_val<'a>(j: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":");
    let i = j.find(&needle)?;
    let rest = j[i + needle.len()..].trim_start();
    let end = rest.find([',', '}', ']', ' ', '\n', '\r']).unwrap_or(rest.len());
    Some(&rest[..end])
}

/// Pass 21: extract a shallow brace-balanced JSON object for "key":{...}.
fn json_obj_val<'a>(j: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":");
    let i = j.find(&needle)?;
    let rest = j[i + needle.len()..].trim_start();
    if !rest.starts_with('{') { return None; }
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;
    for (idx, b) in rest.bytes().enumerate() {
        if in_str {
            if esc { esc = false; }
            else if b == b'\\' { esc = true; }
            else if b == b'"' { in_str = false; }
        } else {
            match b {
                b'"' => in_str = true,
                b'{' => depth += 1,
                b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 { return Some(&rest[..=idx]); }
                }
                _ => {}
            }
        }
    }
    None
}

/// Pass 21: parse JSON stdout of swarmhud-s10-net fleet-telemetry into FleetNodeHud rows.
pub fn parse_fleet_telemetry_json(raw: &str) -> Vec<swarmhud_tui::FleetNodeHud> {
    let self_host = json_unescape_str(raw, "self").unwrap_or_default();
    let Some(nodes_pos) = raw.find("\"nodes\":[") else { return Vec::new(); };
    let rest = &raw[nodes_pos + 9..];
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start: Option<usize> = None;
    let mut in_str = false;
    let mut esc = false;
    for (idx, b) in rest.bytes().enumerate() {
        if in_str {
            if esc { esc = false; }
            else if b == b'\\' { esc = true; }
            else if b == b'"' { in_str = false; }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => {
                if depth == 0 { start = Some(idx); }
                depth += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if let Some(s) = start.take() {
                        let obj = &rest[s..=idx];
                        if let Some(host) = json_unescape_str(obj, "host") {
                            let active_flow = json_obj_val(obj, "active_flow").and_then(|fo| {
                                Some(swarmhud_tui::HudFlow {
                                    from: json_unescape_str(fo, "from")?,
                                    to: json_unescape_str(fo, "to")?,
                                    link: json_unescape_str(fo, "link").unwrap_or_else(|| "MESH".into()),
                                    tok_per_s: json_raw_val(fo, "tok_per_s").and_then(|v| v.parse().ok()).unwrap_or(0.0),
                                })
                            });
                            let is_local = !self_host.is_empty() && host.eq_ignore_ascii_case(&self_host);
                            out.push(swarmhud_tui::FleetNodeHud {
                                host,
                                is_local,
                                roles: json_unescape_str(obj, "roles").unwrap_or_default(),
                                chip: json_unescape_str(obj, "chip_name").unwrap_or_default(),
                                engine: json_unescape_str(obj, "engine").unwrap_or_else(|| "unknown".into()),
                                link: json_unescape_str(obj, "link").unwrap_or_else(|| "OFFLINE".into()),
                                online: json_raw_val(obj, "online") == Some("true"),
                                verified: json_raw_val(obj, "verified") == Some("true"),
                                gpu_util_pct: json_raw_val(obj, "gpu_util_pct").and_then(|v| v.parse().ok()),
                                gpu_temp_c: json_raw_val(obj, "gpu_temp_c").and_then(|v| v.parse().ok()),
                                gpu_cores: json_raw_val(obj, "gpu_cores").and_then(|v| v.parse().ok()),
                                mem_used_mib: json_raw_val(obj, "mem_used_mib").and_then(|v| v.parse().ok()),
                                mem_total_mib: json_raw_val(obj, "mem_total_mib").and_then(|v| v.parse().ok()),
                                tok_per_s: json_raw_val(obj, "tok_per_s").and_then(|v| v.parse().ok()),
                                active_requests: json_raw_val(obj, "active_requests").and_then(|v| v.parse().ok()).unwrap_or(0),
                                active_flow,
                                gpu_history: Vec::new(),
                                tps_history: Vec::new(),
                            });
                        }
                    }
                }
            }
            b']' if depth == 0 => break,
            _ => {}
        }
    }
    out
}

/// Pass 21: run sibling swarmhud-s10-net fleet-telemetry and return verified FleetNodeHud rows.
pub fn fetch_fleet_telemetry() -> Vec<swarmhud_tui::FleetNodeHud> {
    let Some(node) = sibling() else { return Vec::new(); };
    let Ok(out) = Command::new(&node)
        .args(["fleet-telemetry", "--timeout-ms", "300"])
        .stdin(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() { return Vec::new(); }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_fleet_telemetry_json(&stdout)
}

#[cfg(test)]
mod p21_fleet_telemetry_tests {
    use super::parse_fleet_telemetry_json;

    #[test]
    fn p21_parse_fleet_telemetry_json_extracts_nodes_and_active_flow() {
        let sample = r#"{"self":"node-a","nodes":[{"host":"node-a","roles":"Doctor","engine":"running","current_model":"Qwen3.5-4B","link":"TB","online":true,"verified":true,"gpu_util_pct":12.5,"gpu_temp_c":40.0,"gpu_cores":10,"chip_name":"Apple M5","mem_used_mib":8192,"mem_total_mib":24576,"tok_per_s":55.0,"active_requests":0,"active_flow":null},{"host":"node-b","roles":"Witness","engine":"running","current_model":"Qwen3.5-4B","link":"TB","online":true,"verified":true,"gpu_util_pct":72.0,"gpu_cores":10,"chip_name":"Apple M4","mem_used_mib":9000,"mem_total_mib":16384,"tok_per_s":42.5,"active_requests":1,"active_flow":{"from":"node-a","to":"node-b","link":"TB","tok_per_s":42.5}}]}"#;
        let nodes = parse_fleet_telemetry_json(sample);
        assert_eq!(nodes.len(), 2);
        assert!(nodes[0].is_local);
        assert_eq!(nodes[0].chip, "Apple M5");
        assert_eq!(nodes[0].gpu_util_pct, Some(12.5));
        assert!(!nodes[1].is_local);
        assert_eq!(nodes[1].active_requests, 1);
        let fl = nodes[1].active_flow.as_ref().expect("active flow");
        assert_eq!(fl.from, "node-a");
        assert_eq!(fl.to, "node-b");
        assert_eq!(fl.link, "TB");
    }
}
