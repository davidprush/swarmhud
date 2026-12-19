//! S9-NET-LINE fit (David 2026-12-17 07:49 ET): every S9 NET line renders whole (no truncation) in all 3 themes at
//! every supported size, changes only the NET row (no layout shift) and keeps one padding cell before the border.
use swarmhud::{buffer_text, golden_view_sized, render_buffer};
use swarmhud_tui::{GlyphSet, S9Net, Theme, ThemeId, ColorMode, MIN_HEIGHT, MIN_WIDTH};

fn cases() -> Vec<(S9Net, &'static str, &'static str)> {
    vec![
        (S9Net::Local, "NET: LOCAL  SELF-HEAL UNAVAILABLE", "NET: LOCAL  SELF-HEAL UNAVAILABLE"),
        (S9Net::Hold("DOCTOR".into()), "HOLD: NO DOCTOR", "NET: TB 10.77.0.11 HOLD: NO DOCTOR"),
        (S9Net::Hold("WITNESS".into()), "HOLD: NO WITNESS", "NET: TB 10.77.0.11 HOLD: NO WITNESS"),
        (S9Net::Hold("DOCTOR OR WITNESS".into()), "HOLD: NO DOCTOR OR WITNESS", "NET: TB 10.77.0.11 HOLD: NO DOCTOR OR WITNESS"),
    ]
}

#[test]
fn s9_net_line_fits_every_size_and_theme() {
    let fx = swarmhud::Fixture::parse(&std::fs::read_to_string(swarmhud::golden_fixture_path()).unwrap(), "golden");
    let mut report = Vec::new();
    let mut bad = Vec::new();
    let sizes: Vec<(u16, u16)> = (MIN_WIDTH..=220).step_by(2).flat_map(|c| [MIN_HEIGHT, 40, 44, 60].into_iter().map(move |r| (c, r))).collect();
    for t in ThemeId::ALL {
        let th = Theme::new(t, ColorMode::TrueColor);
        for &(c, r) in &sizes {
            let base = golden_view_sized(&fx, GlyphSet::Full, c, r);
            let t0 = buffer_text(&render_buffer(&base, &th, c, r));
            let Some(net0) = t0.lines().position(|l| l.contains("NET: ")) else { continue };
            for (s, must, full) in cases() {
                let mut vm = base.clone();
                vm.s9_net = Some(s);
                let txt = buffer_text(&render_buffer(&vm, &th, c, r));
                let diff: Vec<usize> = t0.lines().zip(txt.lines()).enumerate().filter(|(_, (a, b))| a != b).map(|(k, _)| k).collect();
                let row = txt.lines().nth(net0).unwrap_or("");
                let whole = row.contains(must);
                let pad = row.split(must).nth(1).is_some_and(|rest| rest.starts_with(' '));
                if !(whole && pad && diff == vec![net0]) { bad.push(format!("{} {c}x{r} '{must}': row '{}'", t.name(), row.trim_end())); }
                if c == 128 && r == 40 && t == ThemeId::Huddy { report.push(format!("128x40 {}: {}", if row.contains(full) { "full" } else { "ip dropped" }, row.trim())); }
            }
        }
    }
    for l in &report { println!("{l}"); }
    assert!(bad.is_empty(), "{} truncated/shifted:\n{}", bad.len(), bad.iter().take(20).cloned().collect::<Vec<_>>().join("\n"));
}
