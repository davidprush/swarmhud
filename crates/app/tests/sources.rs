//! S2 source rules: every dynamic value comes from a live reading, a recording of one, or a
//! labelled simulation; no number is hard-coded in the render path; unavailable is "--", not 0;
//! basic glyph mode uses only PxPlus-safe glyphs; /help documents the theme keys.

use swarmhud::{
    buffer_text, build_view, glyph_mode, golden_view, render_buffer, submit, BusyHistory, Effect, Fixture, Inputs, NodeConfig,
    SwarmSim, UiState, BUSY_HISTORY_LEN, HELP, REF_COLS, REF_ROWS,
};
use swarmhud_proto::{swarm_ip, HTTP_PORT};
use swarmhud_runtime::{ModelRuntime, SimRuntime};
use swarmhud_telemetry::{Snapshot, Thermal};
use swarmhud_tui::{GlyphSet, Tab, Theme, ViewModel};

fn screen(v: &ViewModel) -> String { buffer_text(&render_buffer(v, &Theme::huddy(), REF_COLS, REF_ROWS)) }

fn bare(cfg: NodeConfig, snap: &Snapshot) -> ViewModel {
    let inp = Inputs { cfg, snap, busy: &[], uptime_s: None, runtime: None, swarm: None, io_desc: "TTY".into(), glyphs: GlyphSet::Full };
    build_view(&inp, &UiState::default())
}

/// With every source unavailable, the only digits left on screen are static labels and the node's
/// configuration (node number, swarm number, swarm IP, port). Any other digit would be a number
/// hard-coded in the render path.
#[test]
fn no_hard_coded_numbers_in_render_path() {
    for node in 1..=3u8 {
        let cfg = NodeConfig { node, swarm: 1 };
        let mut t = screen(&bare(cfg, &Snapshot::default()));
        let cfg_tokens = [format!("SWARM #{}", cfg.swarm), format!("{}:{}", swarm_ip(node), HTTP_PORT), swarm_ip(node)];
        let m = swarmhud::BUSY_AXIS_MAX;
        let axis = [format!("{m:.0}┤"), format!("{:.0}┤", m / 2.0), "0┤".to_string()];
        for s in cfg_tokens.iter().chain(axis.iter()).map(String::as_str).chain(["F1:HUD", "F2:APPS", "F2:Apps", "F3:", "GPU 0 ::", "RING-0", "95C"]) {
            t = t.replace(s, "");
        }
        let left: Vec<(usize, &str)> = t.lines().enumerate().filter(|(_, l)| l.chars().any(|c| c.is_ascii_digit())).collect();
        assert!(left.is_empty(), "digits not from a source: {left:#?}");
    }
}

#[test]
fn unavailable_is_dashes_not_zero() {
    let t = screen(&bare(NodeConfig::default(), &Snapshot::default()));
    for want in ["GPU --C -- | --/--G | -- t/s", "CTX --/--", "CORES: --", " --C", "  --%", "USED : -- / -- MiB", "--:--:--", "CRC --------", "GR: --", "TOKS : -- / --", "-- tok/s", "PEAK --", "UNIFIED MEMORY (-- GB)", "WTS --G"] {
        assert!(t.contains(want), "missing {want:?}");
    }
    assert!(!t.contains("SIM"), "nothing is simulated here, so no SIM tag");
    assert!(!t.contains(" 0%") && !t.contains(" 0C"), "unavailable shown as 0");
}

fn fx(temp: &str, busy: &str, used: u64, level: u64, cores: u32, chip: &str, uptime: u64) -> Fixture {
    let text = format!("chip={chip}\ngpu_cores={cores}\nmem_total_bytes={}\nmem_used_bytes={}\npage_size=16384\ngpu_temp_c={temp}\ngpu_busy_pct={busy}\nthermal_level={level}\nos_version=27.2.1\narch=arm64\nbusy_history=10,90,50\nuptime_s={uptime}\n", 16u64 << 30, used << 20);
    Fixture::parse(&text, "test")
}

/// Every telemetry value on screen moves when its source moves.
#[test]
fn telemetry_values_are_driven_by_the_source() {
    let a = screen(&golden_view(&fx("41.0", "12.0", 6000, 0, 8, "Apple M1", 64), GlyphSet::Full));
    let b = screen(&golden_view(&fx("77.0", "88.0", 12000, 2, 10, "Apple M2", 3725), GlyphSet::Full));
    for (sa, sb) in [("41C NOM", "77C HEAVY"), ("  12%", "  88%"), ("USED : 6000", "USED : 12000"), ("nominal", "heavy"), ("CORES: 8 GPU", "CORES: 10 GPU"), ("(Apple M1)", "(Apple M2)"), ("00:01:04", "01:02:05")] {
        assert!(a.contains(sa) && !a.contains(sb), "{sa:?} in A");
        assert!(b.contains(sb) && !b.contains(sa), "{sb:?} in B");
    }
}

/// Runtime values come from the runtime source (a labelled simulation in S2) and move with it.
#[test]
fn runtime_values_are_driven_and_labelled() {
    let f = fx("41.0", "12.0", 6000, 0, 8, "Apple M1", 64);
    let cfg = NodeConfig::default();
    let mk = |tick: u64| {
        let rt = SimRuntime::at(32_768, tick);
        let inp = Inputs { cfg, snap: &f.snap, busy: &f.busy, uptime_s: f.uptime_s, runtime: Some((rt.stats(), rt.simulated())), swarm: None, io_desc: "TTY".into(), glyphs: GlyphSet::Full };
        screen(&build_view(&inp, &UiState::default()))
    };
    let (t0, t5) = (mk(0), mk(5));
    assert_ne!(t0, t5);
    assert!(t0.contains("TOKS : 1184 / 32768") && !t5.contains("TOKS : 1184 / 32768"));
    for t in [&t0, &t5] { assert!(t.contains(" SIM: runtime ") && t.contains("QMD TENSOR GRAPH SIM") && !t.contains("NET SIM")); }
}

#[test]
fn swarm_sim_is_labelled() {
    let f = fx("41.0", "12.0", 6000, 0, 8, "Apple M1", 64);
    let cfg = NodeConfig::default();
    let sw = SwarmSim::state(&cfg, &f.snap, "Qwen3.5-4B-MLX-4bit", "Qwen3.5> ");
    let inp = Inputs { cfg, snap: &f.snap, busy: &f.busy, uptime_s: None, runtime: None, swarm: Some((sw, true)), io_desc: "TTY".into(), glyphs: GlyphSet::Full };
    let t = screen(&build_view(&inp, &UiState::default()));
    assert!(t.contains(" SIM: swarm ") && t.contains(" NET SIM ") && t.contains(" TRANSCRIPT SIM "));
}

#[test]
fn basic_glyphs_are_pxplus_safe() {
    let f = fx("41.0", "12.0", 6000, 0, 8, "Apple M1", 64);
    let full = screen(&golden_view(&f, GlyphSet::Full));
    let basic = screen(&golden_view(&f, GlyphSet::Basic));
    assert!(!full.chars().any(|c| "▁▂▃▅▆▇".contains(c)), "charts use solid half/full blocks only");
    assert!(!basic.contains('▁'), "basic set uses only half and full blocks in charts");
    // Glyphs the UI uses; all in PxPlus IBM VGA 8x16 (tests/glyphs.rs checks the font's cmap).
    const ALLOWED: &str = "█▄▀■░─│┌┐└┘├┤┬·¦";
    let bad: Vec<char> = basic.chars().filter(|c| !c.is_ascii() && !ALLOWED.contains(*c)).collect();
    assert!(bad.is_empty(), "non-PxPlus glyphs in basic mode: {bad:?}");
}

#[test]
fn glyph_mode_precedence() {
    assert_eq!(glyph_mode(None, None, Some("ghostty")), GlyphSet::Full);
    assert_eq!(glyph_mode(None, None, Some("Apple_Terminal")), GlyphSet::Basic);
    assert_eq!(glyph_mode(None, Some("basic"), Some("ghostty")), GlyphSet::Basic);
    assert_eq!(glyph_mode(None, Some("full"), Some("Apple_Terminal")), GlyphSet::Full);
    assert_eq!(glyph_mode(Some("full"), Some("basic"), Some("Apple_Terminal")), GlyphSet::Full);
    assert_eq!(glyph_mode(Some("basic"), None, None), GlyphSet::Basic);
}

#[test]
fn help_documents_theme_keys_and_commands_work() {
    let mut ui = UiState::default();
    assert_eq!(submit("/help", &mut ui, "NET TB"), Effect::None);
    let text: Vec<&str> = ui.log.iter().map(|l| l.text.as_str()).collect();
    assert!(text.contains(&"Themes: Ctrl+T (next theme) F5 (HUDdy) F6 (Matrix) F7 (Fault)"));
    assert_eq!(text.len(), HELP.len());
    submit("/effort", &mut ui, "");
    assert_eq!(ui.effort, "LOW");
    submit("/tools", &mut ui, "");
    assert!(ui.tools);
    submit("/apps", &mut ui, "");
    assert_eq!(ui.tab, Tab::Apps);
    submit("/net", &mut ui, "NET TB 10.77.0.11 LIVE (SIM)");
    assert_eq!(ui.log.last().unwrap().text, "NET TB 10.77.0.11 LIVE (SIM)");
    submit("/bogus", &mut ui, "");
    assert!(ui.log.last().unwrap().text.starts_with("Unknown command: /bogus"));
    submit("/clear", &mut ui, "");
    assert!(ui.log.is_empty() && ui.cleared);
    assert_eq!(submit("/reset", &mut ui, ""), Effect::ResetRuntime);
}

#[test]
fn busy_history_skips_unavailable() {
    let mut h = BusyHistory::default();
    h.push(None);
    assert!(h.0.is_empty());
    for i in 0..100 { h.push(Some(i as f32)); }
    assert_eq!(h.0.len(), BUSY_HISTORY_LEN);
    assert_eq!(*h.0.last().unwrap(), 99.0);
}

#[test]
fn fixture_roundtrip() {
    let f = fx("41.5", "12.0", 6000, 1, 8, "Apple M1", 64);
    assert_eq!(f.snap.thermal, Some(Thermal::Moderate));
    let g = Fixture::parse(&f.to_record(), "test");
    assert_eq!(f, g);
}

#[test]
fn axis_max_rounds_up() {
    use swarmhud::axis_max;
    assert_eq!(axis_max(31.2), 40.0);
    assert_eq!(axis_max(100.0), 100.0);
    assert_eq!(axis_max(166.4), 200.0);
    assert_eq!(axis_max(0.0), 1.0);
    assert_eq!(axis_max(f32::NAN), 1.0);
}
