//! S2 lock gate. David approved the round-2 render on 16 Dec 2026 (17:08 EST). The 128x40 goldens
//! (load and idle fixtures, HUDdy/Matrix/Fault, full and basic glyphs) are frozen in golden/s2_locked/
//! with a SHA-256 manifest. This test fails any build whose 128x40 render differs from that baseline in
//! any cell (glyph, fg, bg or bold), unless every differing cell is covered by an entry in
//! golden/approved_changes.toml (id, reason, files, region, date). UPDATE_GOLDEN never touches the
//! locked copies. The 128x44 golden is not locked.

use std::collections::HashMap;
use std::path::PathBuf;
use swarmhud::{golden_fixture_path, golden_view_sized, render_buffer, Fixture, REF_COLS, REF_ROWS};
use swarmhud_tui::{ColorMode, GlyphSet, Theme, ThemeId};

fn golden() -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden") }
fn locked() -> PathBuf { golden().join("s2_locked") }

// ---- SHA-256 (FIPS 180-4), for the manifest check without extra dependencies.
fn sha256(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
        0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
        0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut m = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    m.push(0x80);
    while m.len() % 64 != 56 { m.push(0); }
    m.extend_from_slice(&bits.to_be_bytes());
    for chunk in m.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 { w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]); }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let mj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(mj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for i in 0..8 { h[i] = h[i].wrapping_add(v[i]); }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

// ---- Approvals file: a small TOML subset ([[change]] tables of string / string-array values).
#[derive(Debug, Default, Clone)]
struct Approval { id: String, reason: String, files: Vec<String>, region: String, date: String, relocked: String, rows: (usize, usize), cols: (usize, usize) }

fn parse_range(s: &str) -> Option<(usize, usize)> {
    let (a, b) = s.trim().split_once('-').unwrap_or((s.trim(), s.trim()));
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

fn approvals() -> Vec<Approval> {
    let text = std::fs::read_to_string(golden().join("approved_changes.toml")).expect("golden/approved_changes.toml must exist");
    let mut out: Vec<Approval> = Vec::new();
    for raw in text.lines() {
        let line = raw.split(" #").next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        if line == "[[change]]" { out.push(Approval::default()); continue; }
        let (k, v) = line.split_once('=').unwrap_or_else(|| panic!("approved_changes.toml: bad line {raw:?}"));
        let a = out.last_mut().unwrap_or_else(|| panic!("approved_changes.toml: {raw:?} outside a [[change]] table"));
        let v = v.trim();
        let s = || v.trim_matches('"').to_string();
        match k.trim() {
            "id" => a.id = s(),
            "reason" => a.reason = s(),
            "date" => a.date = s(),
            "region" => a.region = s(),
            // Set once the approved change has been folded into a re-lock: kept as a record, no longer a whitelist.
            "relocked" => a.relocked = s(),
            "files" => a.files = v.trim_matches(|c| c == '[' || c == ']').split(',').map(|x| x.trim().trim_matches('"').to_string()).filter(|x| !x.is_empty()).collect(),
            other => panic!("approved_changes.toml: unknown key {other:?}"),
        }
    }
    for a in &mut out {
        assert!(!a.id.is_empty() && !a.reason.is_empty() && !a.date.is_empty() && !a.files.is_empty() && !a.region.is_empty(),
            "approval {:?} needs id, reason, files, region and date", a.id);
        // region = "rows A-B, cols C-D" (0-based, inclusive)
        for part in a.region.split(',') {
            let p = part.trim();
            if let Some(r) = p.strip_prefix("rows") { a.rows = parse_range(r).unwrap_or_else(|| panic!("{}: bad rows", a.id)); }
            else if let Some(c) = p.strip_prefix("cols") { a.cols = parse_range(c).unwrap_or_else(|| panic!("{}: bad cols", a.id)); }
            else { panic!("{}: region must be \"rows A-B, cols C-D\"", a.id); }
        }
    }
    out
}

// ---- Locked file decoding.
fn decode_styles(t: &str) -> Vec<Vec<String>> {
    let (legend, grid) = t.split_once("--\n").expect("styles file has a legend");
    let map: HashMap<char, String> = legend.lines().filter_map(|l| { let mut c = l.chars(); let k = c.next()?; Some((k, c.as_str().trim().to_string())) }).collect();
    grid.lines().map(|l| l.chars().map(|k| map.get(&k).cloned().unwrap_or_else(|| format!("?{k}"))).collect()).collect()
}

/// (row, col) cells where the render differs from the locked text + styles.
fn diff(name: &str, buf_text: &str, buf_styles: &str) -> Vec<(usize, usize)> {
    let lt = std::fs::read_to_string(locked().join(format!("{name}.txt"))).unwrap();
    let ls = std::fs::read_to_string(locked().join(format!("{name}.styles.txt"))).unwrap();
    let (a, b): (Vec<Vec<char>>, Vec<Vec<char>>) = (lt.lines().map(|l| l.chars().collect()).collect(), buf_text.lines().map(|l| l.chars().collect()).collect());
    let (sa, sb) = (decode_styles(&ls), decode_styles(buf_styles));
    let mut d = Vec::new();
    let rows = a.len().max(b.len());
    for y in 0..rows {
        let w = a.get(y).map_or(0, Vec::len).max(b.get(y).map_or(0, Vec::len));
        for x in 0..w {
            let same = a.get(y).and_then(|r| r.get(x)) == b.get(y).and_then(|r| r.get(x))
                && sa.get(y).and_then(|r| r.get(x)) == sb.get(y).and_then(|r| r.get(x));
            if !same { d.push((y, x)); }
        }
    }
    d
}

fn locked_names() -> Vec<String> {
    let mut v = Vec::new();
    for pre in ["", "idle_"] {
        for id in ThemeId::ALL {
            for suf in ["", "_basic"] { v.push(format!("{pre}node01_{}_128x40{suf}", id.name())); }
        }
    }
    v
}

#[test]
fn locked_baseline_matches_its_manifest() {
    let man = std::fs::read_to_string(locked().join("MANIFEST.sha256")).expect("golden/s2_locked/MANIFEST.sha256");
    let mut listed = 0;
    for line in man.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
        let (sum, file) = line.split_once("  ").expect("manifest line: <sha256>  <file>");
        let data = std::fs::read(locked().join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_eq!(sha256(&data), sum, "locked file {file} was modified");
        listed += 1;
    }
    assert_eq!(listed, locked_names().len() * 2, "manifest must list every locked .txt and .styles.txt");
    assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
}

#[test]
fn render_at_128x40_matches_the_locked_s2_baseline_or_an_approved_change() {
    let approvals: Vec<Approval> = approvals().into_iter().filter(|a| a.relocked.is_empty()).collect();
    let mut failures = Vec::new();
    for (fx, pre) in [("botmachine_telemetry.txt", ""), ("botmachine_telemetry_idle.txt", "idle_")] {
        let p = golden_fixture_path().with_file_name(fx);
        let f = Fixture::parse(&std::fs::read_to_string(&p).unwrap(), "BotMachine recording");
        for (g, suf) in [(GlyphSet::Full, ""), (GlyphSet::Basic, "_basic")] {
            let v = golden_view_sized(&f, g, REF_COLS, REF_ROWS);
            for id in ThemeId::ALL {
                let name = format!("{pre}node01_{}_128x40{suf}", id.name());
                let buf = render_buffer(&v, &Theme::new(id, ColorMode::TrueColor), REF_COLS, REF_ROWS);
                let cells = diff(&name, &swarmhud::buffer_text(&buf), &swarmhud::buffer_styles(&buf));
                let unapproved: Vec<_> = cells.iter().filter(|(y, x)| !approvals.iter().any(|a|
                    (a.files.iter().any(|f| f == "*" || *f == name)) && (a.rows.0..=a.rows.1).contains(y) && (a.cols.0..=a.cols.1).contains(x))).collect();
                if !unapproved.is_empty() {
                    let (r0, r1) = (unapproved.iter().map(|c| c.0).min().unwrap(), unapproved.iter().map(|c| c.0).max().unwrap());
                    let (c0, c1) = (unapproved.iter().map(|c| c.1).min().unwrap(), unapproved.iter().map(|c| c.1).max().unwrap());
                    failures.push(format!("{name}: {} unapproved cells differ, rows {r0}-{r1}, cols {c0}-{c1}", unapproved.len()));
                }
            }
        }
    }
    assert!(failures.is_empty(), "128x40 render drifted from the locked S2 baseline (add an entry to golden/approved_changes.toml only for an approved fix):\n{}", failures.join("\n"));
}

#[test]
fn approvals_file_parses_and_regions_are_on_screen() {
    for a in approvals() {
        assert!(a.rows.1 < REF_ROWS as usize && a.cols.1 < REF_COLS as usize && a.rows.0 <= a.rows.1 && a.cols.0 <= a.cols.1, "{}: region off screen", a.id);
        assert!(a.date.len() == 10 && a.date.as_bytes()[4] == b'-', "{}: date must be YYYY-MM-DD", a.id);
        for f in &a.files { assert!(f == "*" || locked_names().contains(f), "{}: unknown locked file {f}", a.id); }
        assert!(a.relocked.is_empty() || (a.relocked.len() == 10 && a.relocked >= a.date), "{}: relocked must be YYYY-MM-DD, not before date", a.id);
        let _ = (&a.reason, &a.id);
    }
}

#[test]
fn gate_detects_a_changed_render() {
    // Matrix colours compared against the locked HUDdy file must show up as differing cells.
    let p = golden_fixture_path();
    let f = Fixture::parse(&std::fs::read_to_string(&p).unwrap(), "BotMachine recording");
    let buf = render_buffer(&golden_view_sized(&f, GlyphSet::Full, REF_COLS, REF_ROWS), &Theme::new(ThemeId::Matrix, ColorMode::TrueColor), REF_COLS, REF_ROWS);
    let d = diff("node01_huddy_128x40", &swarmhud::buffer_text(&buf), &swarmhud::buffer_styles(&buf));
    assert!(d.len() > 1000, "gate did not see a theme change ({} cells)", d.len());
}
