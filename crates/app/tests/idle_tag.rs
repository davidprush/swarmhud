//! Decision 2: GPU temperature exactly 30.00 C while GPU busy < 3 % gets a dim "idle" tag.

use swarmhud::{buffer_styles, buffer_text, build_view, render_buffer, Inputs, NodeConfig, UiState, REF_COLS, REF_ROWS};
use swarmhud_telemetry::Snapshot;
use swarmhud_tui::{GlyphSet, Theme};

fn snap(temp: &str, busy: &str) -> Snapshot {
    Snapshot::from_record(&format!("chip=Apple M1\ngpu_temp_c={temp}\ngpu_busy_pct={busy}\nmem_total_bytes=17179869184\n"), "test")
}

fn view(temp: &str, busy: &str) -> swarmhud_tui::ViewModel {
    let s = snap(temp, busy);
    let inp = Inputs { cfg: NodeConfig::default(), snap: &s, busy: &[], uptime_s: None, runtime: None, swarm: None, io_desc: "TTY".into(), glyphs: GlyphSet::Full };
    build_view(&inp, &UiState::default())
}

#[test]
fn idle_tag_only_at_the_30c_floor_when_gpu_is_idle() {
    assert!(view("30.00", "0.0").gpu_temp_idle);
    assert!(view("30.00", "2.9").gpu_temp_idle);
    assert!(!view("30.00", "3.0").gpu_temp_idle);
    assert!(!view("30.00", "50").gpu_temp_idle);
    assert!(!view("30.50", "0.0").gpu_temp_idle);
    assert!(!view("41.00", "0.0").gpu_temp_idle);
    assert!(!view("", "0.0").gpu_temp_idle);
    assert!(!view("30.00", "").gpu_temp_idle);
}

#[test]
fn idle_tag_is_rendered_dim_after_the_reading() {
    let buf = render_buffer(&view("30.00", "1.0"), &Theme::huddy(), REF_COLS, REF_ROWS);
    let t = buffer_text(&buf);
    let rows: Vec<&str> = t.lines().collect();
    assert!(rows[1].contains("GPU 30C ") && rows[1].contains("CTX --/--"), "top bar unchanged and not clipped: {:?}", rows[1]);
    let temp_row = rows.iter().find(|r| r.contains("TEMP : ")).expect("TEMP row");
    assert!(temp_row.contains("TEMP : 30C idle "), "TEMP row: {temp_row:?}");
    // The tag is dim (muted), the reading itself keeps its colour.
    let styles = buffer_styles(&buf);
    let (legend, _) = styles.split_once("\n--\n").unwrap();
    let muted = legend.lines().find(|l| l.contains("fg=7d93ad") && l.contains("bg=0d192c")).map(|l| l.chars().next().unwrap());
    assert!(muted.is_some(), "muted-on-panel style missing");
    let busy = buffer_text(&render_buffer(&view("30.00", "40.0"), &Theme::huddy(), REF_COLS, REF_ROWS));
    assert!(!busy.contains("30C idle"));
}
