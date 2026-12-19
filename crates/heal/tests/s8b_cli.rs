//! S8b audit: help and usage errors of swarmhud-s7-sim and swarmhud-s8-net.
use std::process::{Command, Stdio};

fn run(bin: &str, args: &[&str]) -> (i32, String, String) {
    let o = Command::new(bin).args(args).stdin(Stdio::null()).output().expect("run");
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

#[test]
fn help_and_usage_errors() {
    for (bin, name, words) in [
        (env!("CARGO_BIN_EXE_swarmhud-s7-sim"), "swarmhud-s7-sim", &["run <dir>", "heal bad-patch forged replay disagree drop-doctor drop-witness failover", "node <dir> <id> <keyfile>"][..]),
        (env!("CARGO_BIN_EXE_swarmhud-s8-net"), "swarmhud-s8-net", &["run <dir> <runs> <primary-ipv4>", "kc-probe <dir>", "node <dir> <id> <keychain>"][..]),
    ] {
        for h in ["--help", "-h", "help"] {
            let (code, out, err) = run(bin, &[h]);
            assert_eq!(code, 0, "{name} {h}");
            assert!(out.starts_with(&format!("usage: {name} ")), "{name} {h}: {out}");
            for w in words { assert!(out.contains(w), "{name} help mentions {w}"); }
            assert!(!out.contains(" .. "), "{name}: no '..' placeholders");
            assert!(err.is_empty());
        }
        let (code, out, err) = run(bin, &["bogus"]);
        assert_eq!(code, 2, "{name} bogus");
        assert!(out.is_empty());
        assert!(err.starts_with(&format!("{name}: unknown command 'bogus'\nusage: {name} ")), "{name}: {err}");
        let (code, _, err) = run(bin, &[]);
        assert_eq!(code, 2, "{name} with no command");
        assert!(err.starts_with(&format!("usage: {name} ")));
        let (code, _, err) = run(bin, &["run"]);
        assert_eq!(code, 1, "{name} run without a dir");
        assert!(err.contains("missing argument 1 (see --help)"), "{name}: {err}");
    }
}
