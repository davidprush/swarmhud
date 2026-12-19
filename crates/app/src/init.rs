//! S10 Pass 18 guided first-run onboarding (`swarmhud init` + unconfigured auto-detect).
//! Zero hardcoded hostnames, IPs, or user paths; writes mode 0600 configs after Proceed? [y/n].

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use crate::hud_cfg::{config_dir, user_home};

/// True when neither engine-s10.conf nor fleet-s10-peers.txt exists under ~/.config/swarmhud.
/// Already-provisioned Macs return false and launch straight into the live HUD.
pub fn is_unconfigured(home: &Path) -> bool {
    let dir = config_dir(home);
    !dir.join("engine-s10.conf").is_file() && !dir.join("fleet-s10-peers.txt").is_file()
}

/// Detect a local MLX engine launcher script under $HOME/.local/share/swarmhud-s10 (no hardcoded user paths).
pub fn detect_local_engine_cmd(home: Option<&Path>) -> Option<String> {
    let h = home?;
    let base = h.join(".local").join("share").join("swarmhud-s10");
    for rel in ["run-engine.sh", "engine/run-engine.sh"] {
        let p = base.join(rel);
        if p.is_file() {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    None
}

fn default_host_label() -> String {
    let raw = std::env::var("HOSTNAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            std::process::Command::new("/bin/hostname")
                .arg("-s")
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
        })
        .unwrap_or_else(|| "local-mac".into());
    let cleaned: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if cleaned.is_empty() { "local-mac".into() } else { cleaned }
}

fn write_0600(path: &Path, body: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, body)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn prompt_line<R: BufRead, W: Write>(stdin: &mut R, stdout: &mut W, label: &str) -> io::Result<String> {
    write!(stdout, "{label}")?;
    stdout.flush()?;
    let mut line = String::new();
    stdin.read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// Ask a simple Proceed? [y/n] question (ONLY y or Y returns true).
pub fn confirm_yn<R: BufRead, W: Write>(stdin: &mut R, stdout: &mut W, prompt: &str) -> io::Result<bool> {
    let ans = prompt_line(stdin, stdout, &format!("{prompt} Proceed? [y/n] "))?;
    Ok(matches!(ans.as_str(), "y" | "Y"))
}

/// Parse a user-entered peer entry into a 5-column fleet-s10-peers.txt line:
/// accepts either `HOST IP [HTTP_PORT]` or full 5-column `HOST TB ETH WIFI HTTP`.
pub fn parse_peer_entry(line: &str) -> Option<String> {
    let toks: Vec<&str> = line.split_whitespace().collect();
    match toks.len() {
        2 => {
            let host = toks[0].to_ascii_lowercase();
            let ip = toks[1];
            Some(format!("{host} - {ip}:18451 - {ip}:18453"))
        }
        3 => {
            let host = toks[0].to_ascii_lowercase();
            let ip = toks[1];
            let port: u16 = toks[2].parse().ok()?;
            Some(format!("{host} - {ip}:18451 - {ip}:{port}"))
        }
        5 => {
            let host = toks[0].to_ascii_lowercase();
            Some(format!("{host} {} {} {} {}", toks[1], toks[2], toks[3], toks[4]))
        }
        _ => None,
    }
}

/// Run the interactive guided first-run onboarding wizard.
/// Returns Ok(true) if configs were written, Ok(false) if cancelled.
pub fn run_wizard<R: BufRead, W: Write>(
    cfg_dir: &Path,
    home: Option<&Path>,
    stdin: &mut R,
    stdout: &mut W,
) -> io::Result<bool> {
    writeln!(stdout, "SwarmHUD Guided First-Run Setup")?;
    writeln!(stdout, "Config directory: {}", cfg_dir.display())?;
    writeln!(stdout)?;

    // 1. Mode: Standalone vs Swarm
    writeln!(stdout, "1) Mode:")?;
    writeln!(stdout, "   1) Standalone (single Mac, autonomous local MLX)")?;
    writeln!(stdout, "   2) Swarm (create/join multi-Mac peer fleet)")?;
    let mode_in = prompt_line(stdin, stdout, "Select mode [1-2] (default 1): ")?;
    let swarm_mode = matches!(mode_in.as_str(), "2" | "swarm" | "Swarm");
    let mode_label = if swarm_mode { "swarm" } else { "standalone" };

    // 2. Node role
    writeln!(stdout, "\n2) Node role:")?;
    writeln!(stdout, "   1) Doctor")?;
    writeln!(stdout, "   2) Witness")?;
    writeln!(stdout, "   3) Owner")?;
    writeln!(stdout, "   4) Peer (Witness)")?;
    let role_in = prompt_line(stdin, stdout, "Select role [1-4] (default 1): ")?;
    let role = match role_in.to_ascii_lowercase().as_str() {
        "2" | "witness" => "Witness",
        "3" | "owner" => "Owner",
        "4" | "peer" => "Witness",
        _ => "Doctor",
    };

    // 3. Remote-admin level
    writeln!(stdout, "\n3) Remote-admin level:")?;
    writeln!(stdout, "   1) read (read-only status/fit/logs, recommended default)")?;
    writeln!(stdout, "   2) manage (allow signed remote engine/model control)")?;
    let admin_in = prompt_line(stdin, stdout, "Select remote-admin level [1-2] (default 1): ")?;
    let admin_level = match admin_in.to_ascii_lowercase().as_str() {
        "2" | "manage" => "manage",
        _ => "read",
    };

    // 4. Local MLX engine detection / wiring
    let detected_cmd = detect_local_engine_cmd(home);
    writeln!(stdout, "\n4) Local MLX engine wiring:")?;
    if let Some(ref cmd) = detected_cmd {
        writeln!(stdout, "   Detected local engine script: {cmd}")?;
    } else {
        writeln!(stdout, "   No local run-engine.sh detected yet (you can enter a command or leave blank).")?;
    }
    let port_in = prompt_line(stdin, stdout, "Local MLX TCP port (default 18430): ")?;
    let port: u16 = port_in.parse().unwrap_or(18430);
    let cmd_prompt = match &detected_cmd {
        Some(c) => format!("Local MLX launch command (Enter for {c}): "),
        None => "Local MLX launch command (optional, Enter to skip): ".into(),
    };
    let cmd_in = prompt_line(stdin, stdout, &cmd_prompt)?;
    let engine_cmd = if !cmd_in.is_empty() {
        Some(cmd_in)
    } else {
        detected_cmd
    };

    // 5. Node host label + Swarm peers
    let def_host = default_host_label();
    let host_in = prompt_line(stdin, stdout, &format!("\n5) Local node name (default {def_host}): "))?;
    let local_host = if host_in.is_empty() {
        def_host
    } else {
        host_in.to_ascii_lowercase()
    };

    let mut peer_lines: Vec<String> = Vec::new();
    if swarm_mode {
        writeln!(stdout, "\n   Swarm peer discovery / entry:")?;
        writeln!(stdout, "   Enter peers as: <host> <ip> [http_port]  (or 5-column HOST TB ETH WIFI HTTP)")?;
        writeln!(stdout, "   Press Enter on an empty line when finished.")?;
        let self_ip_in = prompt_line(stdin, stdout, "   This Mac's LAN/TB IP for peer table (default 127.0.0.1): ")?;
        let self_ip = if self_ip_in.is_empty() { "127.0.0.1".into() } else { self_ip_in };
        peer_lines.push(format!("{local_host} - {self_ip}:18451 - {self_ip}:18453"));
        loop {
            let p_in = prompt_line(stdin, stdout, "   Add peer (blank to finish): ")?;
            if p_in.is_empty() {
                break;
            }
            if let Some(parsed) = parse_peer_entry(&p_in) {
                peer_lines.push(parsed);
            } else {
                writeln!(stdout, "   Invalid peer format; expected '<host> <ip> [port]' or 5 columns.")?;
            }
        }
    }

    // 6. Summary + Proceed? [y/n]
    writeln!(stdout, "\nSummary of files to write (mode 0600) in {}:", cfg_dir.display())?;
    writeln!(stdout, "  - hud-defaults.conf  (mode=mlx, auto_attach=true, live_poll=true, chat_route=auto)")?;
    writeln!(
        stdout,
        "  - engine-s10.conf    (engine_port={port}{})",
        engine_cmd.as_ref().map(|c| format!(", engine_cmd={c}")).unwrap_or_default()
    )?;
    writeln!(stdout, "  - node-s8.conf       (mac={local_host}, roles={role}, mode={mode_label})")?;
    writeln!(stdout, "  - remote-admin.conf  (remote_admin={admin_level})")?;
    if swarm_mode {
        writeln!(stdout, "  - fleet-s10-peers.txt ({} entries)", peer_lines.len())?;
    }
    writeln!(stdout)?;

    if !confirm_yn(stdin, stdout, "Write SwarmHUD configuration files?")? {
        writeln!(stdout, "Cancelled (nothing written).")?;
        return Ok(false);
    }

    // Atomic 0600 writes
    let hud_defaults = "# SwarmHUD HUD defaults (created by swarmhud init)\nmode=mlx\nauto_attach=true\nlive_poll=true\nchat_route=auto\n";
    write_0600(&cfg_dir.join("hud-defaults.conf"), hud_defaults)?;

    let mut eng_body = format!("# SwarmHUD local MLX engine config (created by swarmhud init)\nengine_port={port}\n");
    if let Some(cmd) = engine_cmd {
        eng_body.push_str(&format!("engine_cmd={cmd}\n"));
    }
    write_0600(&cfg_dir.join("engine-s10.conf"), &eng_body)?;

    let node_body = format!("# SwarmHUD node config (created by swarmhud init)\nmac={local_host}\nroles={role}\nmode={mode_label}\n");
    write_0600(&cfg_dir.join("node-s8.conf"), &node_body)?;

    let ra_body = format!("# SwarmHUD S10 remote-admin policy (created by swarmhud init)\nremote_admin={admin_level}\n");
    write_0600(&cfg_dir.join("remote-admin.conf"), &ra_body)?;

    if swarm_mode {
        let mut pt = String::from("# SwarmHUD S10 peer table (created by swarmhud init)\n# HOST TB ETH WIFI HTTP\n");
        for pl in &peer_lines {
            pt.push_str(pl);
            pt.push('\n');
        }
        write_0600(&cfg_dir.join("fleet-s10-peers.txt"), &pt)?;
    }

    writeln!(stdout, "SwarmHUD configuration written cleanly (mode 0600).")?;
    Ok(true)
}

/// CLI entry point for `swarmhud init [--config-dir DIR]`.
pub fn cli_main(args: &[String]) -> i32 {
    let mut cfg_dir_override: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!("Usage: swarmhud init [--config-dir DIR]");
                println!("Guided first-run onboarding wizard (Standalone or Swarm, mode 0600 configs).");
                return 0;
            }
            "--config-dir" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("swarmhud init: --config-dir requires a path");
                    return 2;
                };
                cfg_dir_override = Some(PathBuf::from(v));
            }
            other => {
                eprintln!("swarmhud init: unknown argument '{other}'");
                return 2;
            }
        }
        i += 1;
    }
    let home = user_home();
    let cfg_dir = cfg_dir_override
        .or_else(|| std::env::var_os("SWARMHUD_CONFIG_DIR").map(PathBuf::from))
        .or_else(|| home.as_deref().map(config_dir))
        .unwrap_or_else(|| PathBuf::from(".config/swarmhud"));
    let stdin = io::stdin();
    let mut r = stdin.lock();
    let mut w = io::stdout();
    match run_wizard(&cfg_dir, home.as_deref(), &mut r, &mut w) {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("swarmhud init: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn temp_home(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("swarmhud-p18-init-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn standalone_wizard_writes_0600_configs_and_marks_configured() {
        let h = temp_home("standalone");
        assert!(is_unconfigured(&h));
        let cfg = config_dir(&h);
        // Mode=1, Role=3 (Owner), Admin=1 (read), Port=18430, Cmd=blank, Host=test-node, Confirm=y
        let input = "1\n3\n1\n18430\n\ntest-node\ny\n";
        let mut r = Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        let wrote = run_wizard(&cfg, Some(&h), &mut r, &mut out).unwrap();
        assert!(wrote);
        assert!(!is_unconfigured(&h));
        assert!(!cfg.join("fleet-s10-peers.txt").exists());
        for f in ["hud-defaults.conf", "engine-s10.conf", "node-s8.conf", "remote-admin.conf"] {
            let p = cfg.join(f);
            assert!(p.is_file(), "missing {f}");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
            }
        }
        let node_txt = std::fs::read_to_string(cfg.join("node-s8.conf")).unwrap();
        assert!(node_txt.contains("mac=test-node"));
        assert!(node_txt.contains("roles=Owner"));
        let def_txt = std::fs::read_to_string(cfg.join("hud-defaults.conf")).unwrap();
        assert!(def_txt.contains("chat_route=auto"));
        let _ = std::fs::remove_dir_all(&h);
    }

    #[test]
    fn swarm_wizard_writes_peer_table_and_cancel_writes_nothing() {
        let h = temp_home("swarm");
        let cfg = config_dir(&h);
        // Cancel test first
        let cancel_in = "2\n1\n2\n18430\n\nnode-a\n192.0.2.10\nnode-b 192.0.2.11 18453\n\nn\n";
        let mut r = Cursor::new(cancel_in.as_bytes());
        let mut out = Vec::new();
        assert!(!run_wizard(&cfg, Some(&h), &mut r, &mut out).unwrap());
        assert!(is_unconfigured(&h));

        // Now confirm with 'Y'
        let ok_in = "2\n4\n2\n18430\n\nnode-a\n192.0.2.10\nnode-b 192.0.2.11 18453\n\nY\n";
        let mut r2 = Cursor::new(ok_in.as_bytes());
        let mut out2 = Vec::new();
        assert!(run_wizard(&cfg, Some(&h), &mut r2, &mut out2).unwrap());
        assert!(!is_unconfigured(&h));
        let peers = std::fs::read_to_string(cfg.join("fleet-s10-peers.txt")).unwrap();
        assert!(peers.contains("node-a - 192.0.2.10:18451 - 192.0.2.10:18453"));
        assert!(peers.contains("node-b - 192.0.2.11:18451 - 192.0.2.11:18453"));
        let ra = std::fs::read_to_string(cfg.join("remote-admin.conf")).unwrap();
        assert!(ra.contains("remote_admin=manage"));
        let _ = std::fs::remove_dir_all(&h);
    }
}
