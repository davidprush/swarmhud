//! S9 lock gate: the approved S9 NET-line renders (David 2026-12-17 07:49 ET) stay byte-identical to golden/s9_locked
//! (9 JSON files) plus the missing-both renders (S9-HOLD-IP-DROP, approved 2026-12-17 08:25 ET: 3 JSON + 3 PNGs), 15
//! entries in MANIFEST.sha256, and the manifest itself is intact.
use swarmhud::{buffer_json, golden_view_sized, render_buffer};
use swarmhud_tui::{ColorMode, GlyphSet, Theme, ThemeId};
use std::path::PathBuf;

fn locked() -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/s9_locked") }

#[test]
fn s9_locked_manifest_is_intact() {
    let man = std::fs::read_to_string(locked().join("MANIFEST.sha256")).expect("golden/s9_locked/MANIFEST.sha256");
    let lines: Vec<&str> = man.lines().collect();
    assert_eq!(lines.len(), 15);
    assert_eq!(lines.iter().filter(|l| l.ends_with(".json")).count(), 12);
    assert_eq!(lines.iter().filter(|l| l.ends_with("-after-noboth.png")).count(), 3);
    for l in lines {
        let (h, f) = l.split_once("  ").unwrap();
        let got = swarmhud_signing_free_sha(&std::fs::read(locked().join(f)).unwrap());
        assert_eq!(got, h, "{f}");
    }
}

fn swarmhud_signing_free_sha(d: &[u8]) -> String {
    let out = std::process::Command::new("/usr/bin/shasum").args(["-a", "256"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().and_then(|mut c| {
        use std::io::Write;
        c.stdin.take().unwrap().write_all(d)?;
        c.wait_with_output()
    }).unwrap();
    String::from_utf8_lossy(&out.stdout).split_whitespace().next().unwrap_or("").to_string()
}

#[test]
fn approved_s9_renders_match_the_lock() {
    let fx = swarmhud::Fixture::parse(&std::fs::read_to_string(swarmhud::golden_fixture_path()).unwrap(), "golden");
    for t in ThemeId::ALL {
        let th = Theme::new(t, ColorMode::TrueColor);
        for (n, v) in [("local", "local"), ("nodoctor", "hold:doctor"), ("nowitness", "hold:witness"), ("noboth", "hold:both")] {
            let mut vm = golden_view_sized(&fx, GlyphSet::Full, 128, 40);
            vm.s9_net = swarmhud::parse_s9_net(v);
            let got = buffer_json(&render_buffer(&vm, &th, 128, 40), &th);
            let want = std::fs::read_to_string(locked().join(format!("s9_{n}-{}-128x40.json", t.name()))).unwrap();
            assert!(got == want, "s9_{n}-{} differs from the lock", t.name());
        }
    }
}
