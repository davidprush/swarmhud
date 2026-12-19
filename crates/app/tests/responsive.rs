//! Responsive HUD layout (S2 follow-up 1-2).
//! - 128x40: boxes touch, nothing is cut (byte-for-byte equality with the locked S2 baseline is the
//!   lock gate's job, crates/app/tests/s2_lock_gate.rs).
//! - From 44 rows the boxes get 1-row gaps automatically; rows beyond that go to the plots, and the
//!   plots show their middle label (COMPUTE 50, INFERENCE axis_max/2) once they are 3 rows tall.

use swarmhud::{buffer_text, golden_fixture_path, golden_view_sized, render_buffer, Fixture, REF_COLS};
use swarmhud_tui::{GlyphSet, Theme, ViewModel};

const PANEL_X: usize = 80;

fn fixture(name: &str) -> Fixture {
    let p = golden_fixture_path().with_file_name(name);
    Fixture::parse(&std::fs::read_to_string(&p).unwrap(), "BotMachine recording")
}
fn view(fx: &str, g: GlyphSet, rows: u16) -> ViewModel { golden_view_sized(&fixture(fx), g, REF_COLS, rows) }
fn text(v: &ViewModel, rows: u16) -> String { buffer_text(&render_buffer(v, &Theme::huddy(), REF_COLS, rows)) }
fn panel(t: &str) -> Vec<String> { t.lines().map(|l| l.chars().skip(PANEL_X).collect()).collect() }

// 128x40 byte-for-byte equality with the accepted S2 goldens is enforced by the lock gate
// (crates/app/tests/s2_lock_gate.rs, golden/s2_locked/ + golden/approved_changes.toml).

/// Rows (panel-relative text) of box tops and bottoms in the HUD column.
fn boxes(p: &[String]) -> (Vec<usize>, Vec<usize>) {
    let tops = p.iter().enumerate().filter(|(_, l)| l.starts_with('┌')).map(|(i, _)| i).collect();
    let bots = p.iter().enumerate().filter(|(_, l)| l.starts_with('└')).map(|(i, _)| i).collect();
    (tops, bots)
}

#[test]
fn boxes_touch_at_40_rows_and_get_gaps_from_44() {
    for rows in [40u16, 44, 48, 56] {
        let p = panel(&text(&view("botmachine_telemetry.txt", GlyphSet::Full, rows), rows));
        let (tops, bots) = boxes(&p);
        assert_eq!(tops.len(), 6, "{rows} rows: title bar + 5 boxes, got tops {tops:?}");
        assert_eq!(bots.len(), 6, "{rows} rows: every box closed, got bottoms {bots:?}");
        // Pairs: bottom of box k (k >= 1, the title bar always touches GPU 0) to top of box k+1.
        for k in 1..5 {
            let gap = tops[k + 1] - bots[k] - 1;
            let want = usize::from(rows >= 44);
            assert_eq!(gap, want, "{rows} rows: gap after box {k} is {gap}");
            if gap == 1 { assert!(p[bots[k] + 1].trim().is_empty(), "{rows} rows: gap row not blank"); }
        }
        assert_eq!(tops[1], bots[0] + 1, "title bar and GPU 0 touch");
        let t = p.join("\n");
        for want in ["NET: ", "GEN  : ", "TEMP : ", "FREE : ", "GR: ACTIVE"] { assert!(t.contains(want), "{rows} rows: {want:?} cut"); }
    }
}

#[test]
fn extra_rows_go_to_the_plots_and_bring_back_middle_labels() {
    let rt_mid = |v: &ViewModel| format!("{:>3}┤", format!("{:.0}", v.rt.as_ref().unwrap().tps_axis_max / 2.0));
    let plot_rows = |p: &[String]| p.iter().filter(|l| l.contains('┤') || l.chars().nth(4) == Some('│')).count();
    let mut last = 0;
    for rows in [40u16, 44, 48, 52, 60] {
        let v = view("botmachine_telemetry.txt", GlyphSet::Full, rows);
        let p = panel(&text(&v, rows));
        let n = plot_rows(&p);
        assert!(n >= last, "{rows} rows: plots shrank ({n} < {last})");
        last = n;
        let t = p.join("\n");
        let (c50, mid) = (t.contains(" 50┤"), t.contains(&rt_mid(&v)));
        if rows >= 48 {
            assert!(c50, "{rows} rows: COMPUTE 50 label missing");
            assert!(mid, "{rows} rows: INFERENCE middle label {:?} missing", rt_mid(&v));
        }
        if rows <= 44 { assert!(!c50, "{rows} rows: COMPUTE plot too short for 50 but shows it"); }
    }
    assert!(last > 3, "taller grids did not add plot rows");
}
