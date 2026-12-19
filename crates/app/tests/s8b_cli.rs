//! S8b audit: CLI help and usage errors of the swarmhud binary (help on stdout with exit 0; a usage error names the
//! problem, prints the usage on stderr and exits 2; the live HUD refuses a non-TTY cleanly instead of an OS error).
use std::process::{Command, Stdio};

fn run(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_swarmhud")).args(args).stdin(Stdio::null()).output().expect("run swarmhud");
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

#[test]
fn help_goes_to_stdout_with_exit_0() {
    for h in ["--help", "-h"] {
        let (code, out, err) = run(&[h]);
        assert_eq!(code, 0, "{h}");
        assert!(out.starts_with("usage: swarmhud "), "{h}: {out}");
        for flag in ["--link-log", "--engine-chat", "--dump-telemetry", "--help"] { assert!(out.contains(flag), "{h} lists {flag}"); }
        assert!(err.is_empty(), "{h}: nothing on stderr");
    }
}

#[test]
fn usage_errors_name_the_problem_and_exit_2() {
    let cases: [(&[&str], &str); 7] = [
        (&["--bogus"], "swarmhud: unknown argument '--bogus'"),
        (&["--theme", "neon"], "swarmhud: invalid value 'neon' for --theme"),
        (&["--node", "4"], "swarmhud: invalid value '4' for --node"),
        (&["--link"], "swarmhud: --link needs a value"),
        (&["--engine-url", "http://127.0.0.1:1"], "swarmhud: --engine-url needs --engine KIND before it"),
        (&["--engine", "gpt"], "swarmhud: invalid value 'gpt' for --engine"),
        (&["--dump-text", "nope"], "swarmhud: invalid value 'nope' for --dump-text"),
    ];
    for (args, want) in cases {
        let (code, out, err) = run(args);
        assert_eq!(code, 2, "{args:?}");
        assert!(out.is_empty(), "{args:?}: nothing on stdout");
        assert!(err.starts_with(want), "{args:?}: {err}");
        assert!(err.contains("usage: swarmhud "), "{args:?}: usage follows the reason");
    }
}

#[test]
fn dump_size_is_optional_and_an_option_after_the_theme_is_not_swallowed() {
    let (code, with_size, _) = run(&["--dump-text", "huddy", "128x40", "--no-sim", "--telemetry", "none"]);
    assert_eq!(code, 0);
    let (code, without, err) = run(&["--dump-text", "huddy", "--no-sim", "--telemetry", "none"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(with_size, without, "default size is 128x40 and --no-sim still applies");
}

#[test]
fn live_hud_without_a_tty_exits_1_with_a_clear_message() {
    let (code, _, err) = run(&["--telemetry", "none", "--no-sim"]);
    assert_eq!(code, 1);
    assert!(err.starts_with("swarmhud: the HUD needs an interactive terminal"), "{err}");
    assert!(!err.contains("Os {"), "no raw OS error: {err}");
}
