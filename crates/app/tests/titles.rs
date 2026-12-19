//! Inset titles (fix B): every box title sits on its top border, padded with exactly one space on
//! each side, and no border glyph touches or crosses the text. Checked on the golden view, the
//! unavailable view, all themes, both glyph modes, all tabs, and three sizes.

use swarmhud::{build_view, golden_fixture_path, golden_view, render_buffer, Fixture, Inputs, NodeConfig, UiState, REF_COLS, REF_ROWS};
use swarmhud_tui::{ColorMode, GlyphSet, Tab, Theme, ThemeId};
use ratatui::buffer::Buffer;

const BORDER: &str = "─│┌┐└┘├┤┬┴┼";

fn rows(buf: &Buffer) -> Vec<Vec<String>> {
    let a = buf.area;
    (0..a.height).map(|y| (0..a.width).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect()
}

/// Check one row that is a top border (starts with ┌ inside the checked span). Returns titles found.
fn check_border_row(row: &[String], y: usize, ctx: &str, problems: &mut Vec<String>) -> usize {
    let mut found = 0;
    let mut x = 0;
    while x < row.len() {
        if row[x] == "┌" {
            // find matching ┐ on this row
            let Some(end) = (x + 1..row.len()).find(|&e| row[e] == "┐") else { break };
            let seg = &row[x..=end];
            // Maximal runs of non-border cells inside the box's top border.
            let nb = |s: &String| !BORDER.contains(s.chars().next().unwrap_or(' '));
            let mut i = 1;
            while i < seg.len() - 1 {
                if !nb(&seg[i]) { i += 1; continue; }
                let start = i;
                while i < seg.len() - 1 && nb(&seg[i]) { i += 1; }
                let run = &seg[start..i];
                if run.iter().all(|s| s == " ") { continue; } // plain border gap
                found += 1;
                let text: String = run.concat();
                let lead = run.iter().take_while(|s| *s == " ").count();
                let trail = run.iter().rev().take_while(|s| *s == " ").count();
                if lead != 1 || trail != 1 {
                    problems.push(format!("{ctx} row {y}: title run {text:?} has {lead} leading and {trail} trailing spaces (want exactly 1 each)"));
                }
            }
            x = end + 1;
        } else {
            x += 1;
        }
    }
    found
}

#[test]
fn inset_titles_are_padded_and_never_crossed_by_the_border() {
    let fx = Fixture::parse(&std::fs::read_to_string(golden_fixture_path()).unwrap(), "fixture");
    let empty = swarmhud_telemetry::Snapshot::default();
    let mut problems = Vec::new();
    let mut titles = 0;
    for g in [GlyphSet::Full, GlyphSet::Basic] {
        let mut views = vec![golden_view(&fx, g)];
        let inp = Inputs { cfg: NodeConfig::default(), snap: &empty, busy: &[], uptime_s: None, runtime: None, swarm: None, io_desc: "TTY".into(), glyphs: g };
        views.push(build_view(&inp, &UiState::default()));
        for tab in [Tab::Hud, Tab::Apps, Tab::App] {
            for v in &views {
                let mut v = v.clone();
                v.tab = tab;
                for id in ThemeId::ALL {
                    for (c, r) in [(REF_COLS, REF_ROWS), (100, 30), (170, 50)] {
                        let buf = render_buffer(&v, &Theme::new(id, ColorMode::TrueColor), c, r);
                        let ctx = format!("{} {g:?} {tab:?} {c}x{r}", id.name());
                        for (y, row) in rows(&buf).iter().enumerate() {
                            // Only rows that contain a top-left corner start a box.
                            if row.iter().any(|s| s == "┌") { titles += check_border_row(row, y, &ctx, &mut problems); }
                        }
                    }
                }
            }
        }
    }
    assert!(titles > 100, "too few titles checked: {titles}");
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
}

/// The HUD section titles specifically: "┌─ Title ─" on every section box.
#[test]
fn hud_sections_have_their_own_boxes_with_inset_titles() {
    let fx = Fixture::parse(&std::fs::read_to_string(golden_fixture_path()).unwrap(), "fixture");
    let buf = render_buffer(&golden_view(&fx, GlyphSet::Full), &Theme::huddy(), REF_COLS, REF_ROWS);
    let text: Vec<String> = rows(&buf).iter().map(|r| r.concat()).collect();
    for t in ["┌─ GPU 0 :: Apple M1 ─", "┌─ GPU COMPUTE UTIL (NVTOP) ─", "┌─ UNIFIED MEMORY (16 GB) ─", "┌─ INFERENCE & CONTEXT ─ SIM ─", "┌─ RING-0 RUNTIME ─ NET SIM ─"] {
        assert!(text.iter().any(|l| l.contains(t)), "missing {t:?}");
    }
    // Each section box is closed by its own bottom border.
    let bottoms = text.iter().filter(|l| l.chars().nth(80) == Some('└')).count();
    assert_eq!(bottoms, 6, "title bar + 5 sections each have a bottom border");
}
