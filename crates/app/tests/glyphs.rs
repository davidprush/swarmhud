//! Glyph coverage: no rendered cell may use a codepoint the active font (PxPlus IBM VGA 8x16, the
//! default) lacks, in any theme, glyph mode or tab. The font's cmap is checked in as
//! golden/fonts_pxplus_ibm_vga_8x16.cmap.txt (tools/dump_cmap.py, fontTools).

use std::collections::BTreeSet;
use swarmhud::{build_view, golden_fixture_path, golden_view, render_buffer, Fixture, Inputs, NodeConfig, UiState, REF_COLS, REF_ROWS};
use swarmhud_runtime::{ModelRuntime, SimRuntime};
use swarmhud_telemetry::Snapshot;
use swarmhud_tui::{ColorMode, Focus, GlyphSet, Tab, Theme, ThemeId, ViewModel};

fn cmap() -> BTreeSet<u32> {
    let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/fonts_pxplus_ibm_vga_8x16.cmap.txt");
    std::fs::read_to_string(p).expect("cmap list").lines().filter(|l| !l.starts_with('#')).filter_map(|l| u32::from_str_radix(l.trim(), 16).ok()).collect()
}

fn views(g: GlyphSet) -> Vec<ViewModel> {
    let fx = Fixture::parse(&std::fs::read_to_string(golden_fixture_path()).unwrap(), "fixture");
    // A busy history that walks every level, so every chart glyph is exercised.
    let ramp: Vec<f32> = (0..64).map(|i| (i as f32 * 1.6) % 100.0).collect();
    let mut loaded = fx.clone();
    loaded.busy = ramp;
    let mut out = vec![golden_view(&fx, g), golden_view(&loaded, g)];
    let empty = Snapshot::default();
    let inp = Inputs { cfg: NodeConfig::default(), snap: &empty, busy: &[], uptime_s: None, runtime: None, swarm: None, io_desc: "TTY".into(), glyphs: g };
    out.push(build_view(&inp, &UiState::default()));
    for t in [0u64, 7, 13] {
        let rt = SimRuntime::at(32_768, t);
        let inp = Inputs { cfg: NodeConfig::default(), snap: &loaded.snap, busy: &loaded.busy, uptime_s: Some(t), runtime: Some((rt.stats(), true)), swarm: None, io_desc: "TTY".into(), glyphs: g };
        out.push(build_view(&inp, &UiState::default()));
    }
    let mut more = Vec::new();
    for v in &out {
        for (tab, focus) in [(Tab::Apps, Focus::App), (Tab::App, Focus::App), (Tab::Hud, Focus::App)] {
            let mut w = v.clone();
            w.tab = tab;
            w.focus = focus;
            more.push(w);
        }
    }
    out.extend(more);
    out
}

#[test]
fn every_rendered_glyph_is_in_the_pxplus_cmap() {
    let cm = cmap();
    assert!(cm.len() > 700, "cmap list looks wrong ({} entries)", cm.len());
    let mut missing = BTreeSet::new();
    let mut checked = 0;
    for g in [GlyphSet::Full, GlyphSet::Basic] {
        for v in views(g) {
            for id in ThemeId::ALL {
                for (c, r) in [(REF_COLS, REF_ROWS), (100, 30), (170, 50)] {
                    let buf = render_buffer(&v, &Theme::new(id, ColorMode::TrueColor), c, r);
                    for cell in buf.content() {
                        for ch in cell.symbol().chars() {
                            checked += 1;
                            if !cm.contains(&(ch as u32)) { missing.insert(format!("U+{:04X} {ch}", ch as u32)); }
                        }
                    }
                }
            }
        }
    }
    assert!(checked > 100_000);
    assert!(missing.is_empty(), "glyphs missing from PxPlus IBM VGA 8x16: {missing:?}");
}


/// Model replies pass through font_safe: every character it lets through is in the PxPlus cmap.
#[test]
fn model_text_is_made_font_safe() {
    let cm = cmap();
    for c in swarmhud::FONT_SAFE_EXTRA.chars().chain(' '..='~') {
        assert!(cm.contains(&(c as u32)), "font_safe lets through {c:?} (U+{:04X}) which PxPlus lacks", c as u32);
    }
    assert_eq!(swarmhud::font_safe("Doctor — Witness 🚀 中\tok\u{7}"), "Doctor — Witness ? ? ok?");
}
