//! S8b audit: help and usage errors of swarmhud-discover, swarmhud-failover-sim and swarmhud-link-sim.
use std::process::{Command, Stdio};

fn run(bin: &str, args: &[&str]) -> (i32, String, String) {
    let o = Command::new(bin).args(args).stdin(Stdio::null()).output().expect("run");
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

#[test]
fn discover_help_and_usage_errors() {
    let bin = env!("CARGO_BIN_EXE_swarmhud-discover");
    for h in ["--help", "-h"] {
        let (code, out, err) = run(bin, &[h]);
        assert_eq!(code, 0);
        assert!(out.starts_with("usage: swarmhud-discover [--watch SECONDS]"), "{out}");
        assert!(err.is_empty());
    }
    let (code, _, err) = run(bin, &["--bogus"]);
    assert_eq!(code, 2);
    assert!(err.starts_with("swarmhud-discover: unknown argument '--bogus'\nusage: swarmhud-discover"), "{err}");
    let (code, _, err) = run(bin, &["--watch", "soon"]);
    assert_eq!(code, 2);
    assert!(err.starts_with("swarmhud-discover: --watch needs a whole number of seconds"), "{err}");
}

#[test]
fn sims_help_and_usage_errors() {
    for (bin, name) in [(env!("CARGO_BIN_EXE_swarmhud-failover-sim"), "swarmhud-failover-sim"), (env!("CARGO_BIN_EXE_swarmhud-link-sim"), "swarmhud-link-sim")] {
        let (code, out, err) = run(bin, &["--help"]);
        assert_eq!(code, 0, "{name}");
        assert!(out.starts_with(&format!("usage: {name} run <dir>")), "{name}: {out}");
        assert!(out.contains("internal, spawned by run:"));
        assert!(err.is_empty());
        let (code, out, err) = run(bin, &["bogus"]);
        assert_eq!(code, 2, "{name}");
        assert!(out.is_empty());
        assert!(err.starts_with(&format!("{name}: unknown command 'bogus'\nusage: {name} ")), "{err}");
    }
}
