//! Decision 5: if a macOS update breaks the private IOHID sensor API, GPU temperature degrades to
//! the SMC fallback or "unavailable" and the process does not crash. The failure is simulated with
//! SWARMHUD_SIMULATE_HID_FAILURE=1, which makes the runtime symbol lookup behave as if every private
//! symbol were missing. Runs the built binary, so a crash (abort, signal) fails the test.

use std::process::Command;

fn run(args: &[&str], fail: bool) -> (bool, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_swarmhud"));
    c.args(args);
    if fail { c.env("SWARMHUD_SIMULATE_HID_FAILURE", "1"); } else { c.env_remove("SWARMHUD_SIMULATE_HID_FAILURE"); }
    let out = c.output().expect("run swarmhud");
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
}

fn field<'a>(json: &'a str, key: &str) -> &'a str {
    let k = format!("\"{key}\":");
    let i = json.find(&k).unwrap_or_else(|| panic!("{key} missing in {json}")) + k.len();
    let rest = &json[i..];
    let end = rest.find([',', '}']).unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn private_sensor_api_failure_degrades_without_crashing() {
    let (ok, probe) = run(&["--telemetry-probe"], true);
    assert!(ok, "probe crashed or failed with the simulated HID failure");
    assert!(!probe.lines().any(|l| l.starts_with("hid\t")), "HID sensors listed despite simulated failure: {probe}");
    let (ok, json) = run(&["--telemetry-json"], true);
    assert!(ok, "telemetry-json crashed with the simulated HID failure");
    let temp = field(&json, "gpu_temp_c");
    let src = field(&json, "gpu_temp_src");
    assert!(temp == "null" || src.contains("SMC"), "expected unavailable or SMC fallback, got {temp} {src}");
    // Other readings still work.
    if cfg!(target_os = "macos") {
        assert_ne!(field(&json, "gpu_busy_pct"), "", "{json}");
        assert_ne!(field(&json, "mem_used_bytes"), "null", "{json}");
    }
    // Without the simulation the reader still works (macOS with GPU HID sensors).
    let (ok, probe_ok) = run(&["--telemetry-probe"], false);
    assert!(ok);
    if cfg!(target_os = "macos") {
        assert!(probe_ok.lines().any(|l| l.starts_with("hid\t")), "no HID sensors without simulation: {probe_ok}");
    }
}
