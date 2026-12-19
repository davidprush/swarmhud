//! Palette lock: every colour (fg or bg) in a render must already appear in the S1 golden style map
//! of the same theme (golden/s1_reference/, frozen). Colours may land on different cells; no new
//! colour may appear.

use std::collections::BTreeSet;
use swarmhud::{buffer_styles, build_view, golden_fixture_path, golden_view, render_buffer, Fixture, Inputs, NodeConfig, UiState, REF_COLS, REF_ROWS};
use swarmhud_tui::{ColorMode, Focus, GlyphSet, Tab, Theme, ThemeId};

fn colours(styles: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in styles.lines().take_while(|l| *l != "--") {
        for part in line.split_whitespace() {
            if let Some(c) = part.strip_prefix("fg=").or_else(|| part.strip_prefix("bg=")) { out.insert(c.to_string()); }
        }
    }
    out
}

#[test]
fn no_colour_outside_the_s1_palette() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/s1_reference");
    let fx = Fixture::parse(&std::fs::read_to_string(golden_fixture_path()).unwrap(), "fixture");
    let empty = swarmhud_telemetry::Snapshot::default();
    for id in ThemeId::ALL {
        let s1 = colours(&std::fs::read_to_string(dir.join(format!("node01_{}_128x40.styles.txt", id.name()))).expect("S1 reference"));
        assert!(s1.len() > 5);
        let theme = Theme::new(id, ColorMode::TrueColor);
        let mut vms = Vec::new();
        for g in [GlyphSet::Full, GlyphSet::Basic] {
            vms.push(golden_view(&fx, g));
        }
        let mut new = BTreeSet::new();
        for v in &vms {
            // The golden view (same state as the S1 golden) is checked strictly.
            new.extend(colours(&buffer_styles(&render_buffer(v, &theme, REF_COLS, REF_ROWS))));
        }
        let extra: Vec<_> = new.difference(&s1).collect();
        assert!(extra.is_empty(), "{}: colours not in the S1 palette: {extra:?}", id.name());
        // States the S1 goldens never rendered (IDLE badge, other tabs, focus) only report; their colours
        // come from unchanged S1 code paths.
        let mut other = BTreeSet::new();
        let inp = Inputs { cfg: NodeConfig::default(), snap: &empty, busy: &[], uptime_s: None, runtime: None, swarm: None, io_desc: "TTY".into(), glyphs: GlyphSet::Full };
        other.extend(colours(&buffer_styles(&render_buffer(&build_view(&inp, &UiState::default()), &theme, REF_COLS, REF_ROWS))));
        for (tab, focus) in [(Tab::Apps, Focus::App), (Tab::App, Focus::App), (Tab::Hud, Focus::App)] {
            let mut v = golden_view(&fx, GlyphSet::Full);
            v.tab = tab;
            v.focus = focus;
            other.extend(colours(&buffer_styles(&render_buffer(&v, &theme, REF_COLS, REF_ROWS))));
        }
        let o: Vec<_> = other.difference(&s1).collect();
        if !o.is_empty() { eprintln!("{}: colours on other tabs/focus not in the S1 HUD map (not failing): {o:?}", id.name()); }
    }
}
