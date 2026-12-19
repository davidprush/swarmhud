//! S3 fix (a): the CORE bar follows the live GPU sample. With no live samples in the plot (a one-off
//! snapshot) or no reading in the current snapshot it shows "--", never a stale value.

use swarmhud::{buffer_text, build_view, render_buffer, Inputs, NodeConfig, UiState, REF_COLS, REF_ROWS};
use swarmhud_telemetry::Snapshot;
use swarmhud_tui::{GlyphSet, Theme};

fn snap(busy: &str) -> Snapshot {
    Snapshot::from_record(&format!("chip=Apple M1\ngpu_temp_c=45.0\ngpu_busy_pct={busy}\nmem_total_bytes=17179869184\n"), "test")
}

/// (view value, rendered CORE row) for a snapshot and busy history.
fn core(busy_now: &str, history: &[f32]) -> (Option<f32>, String) {
    let s = snap(busy_now);
    let inp = Inputs { cfg: NodeConfig::default(), snap: &s, busy: history, uptime_s: None, runtime: None, swarm: None, io_desc: "TTY".into(), glyphs: GlyphSet::Full };
    let vm = build_view(&inp, &UiState::default());
    let text = buffer_text(&render_buffer(&vm, &Theme::huddy(), REF_COLS, REF_ROWS));
    let row = text.lines().find(|l| l.contains("CORE ")).expect("CORE row").to_string();
    (vm.gpu_busy_pct, row)
}

#[test]
fn core_bar_is_dashes_over_an_empty_plot() {
    // The S3 live render bug: 94 % from a one-off snapshot over an empty plot while the HUD says IDLE.
    let (v, row) = core("94", &[]);
    assert_eq!(v, None);
    assert!(row.contains("--%") && !row.contains("94%"), "{row}");
}

#[test]
fn core_bar_is_dashes_when_the_current_reading_is_missing() {
    // Earlier samples in the plot must not stand in for a missing current one.
    let (v, row) = core("", &[94.0, 90.0]);
    assert_eq!(v, None);
    assert!(row.contains("--%") && !row.contains("90%"), "{row}");
}

#[test]
fn core_bar_shows_the_live_sample() {
    let (v, row) = core("3", &[94.0, 40.0, 3.0]);
    assert_eq!(v, Some(3.0));
    assert!(row.contains("   3%"), "{row}");
    let (v, row) = core("0", &[0.0]);
    assert_eq!(v, Some(0.0));
    assert!(row.contains("   0%"), "{row}");
}
