//! Golden renders: TestBackend buffer snapshots (text + styles) per theme and glyph set at the
//! reference size, from the recorded BotMachine telemetry fixture plus the labelled simulations.
//! Set UPDATE_GOLDEN=1 to rewrite the files under golden/ (then review the PNGs before accepting).

use std::path::PathBuf;
use swarmhud::{buffer_styles, buffer_text, golden_fixture_path, golden_view, golden_view_sized, render_buffer, Fixture, REF_COLS, REF_ROWS};
use swarmhud_tui::{window_title, ColorMode, GlyphSet, Theme, ThemeId, ViewModel};

fn golden_dir() -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden") }

fn check(name: &str, actual: &str) {
    let path = golden_dir().join(name);
    if std::env::var("UPDATE_GOLDEN").as_deref() == Ok("1") {
        std::fs::create_dir_all(golden_dir()).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("missing golden {}: {e} (run with UPDATE_GOLDEN=1)", path.display()));
    if want != actual {
        let first = want.lines().zip(actual.lines()).position(|(a, b)| a != b);
        panic!("golden drift in {name} (first differing line: {first:?})");
    }
}

/// The default golden fixture is recorded under GPU load; the idle recording is kept alongside.
fn fixture() -> Fixture { fixture_at(&golden_fixture_path()) }
fn fixture_at(p: &std::path::Path) -> Fixture {
    Fixture::parse(&std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())), "BotMachine recording")
}
fn vm(g: GlyphSet) -> ViewModel { golden_view(&fixture(), g) }
fn idle_fixture() -> Fixture { fixture_at(&golden_fixture_path().with_file_name("botmachine_telemetry_idle.txt")) }

#[test]
fn idle_golden_text_and_styles_per_theme_and_glyph_set() {
    for (g, suffix) in [(GlyphSet::Full, ""), (GlyphSet::Basic, "_basic")] {
        let v = golden_view(&idle_fixture(), g);
        for id in ThemeId::ALL {
            let buf = render_buffer(&v, &Theme::new(id, ColorMode::TrueColor), REF_COLS, REF_ROWS);
            check(&format!("idle/node01_{}_{}x{}{suffix}.txt", id.name(), REF_COLS, REF_ROWS), &buffer_text(&buf));
            check(&format!("idle/node01_{}_{}x{}{suffix}.styles.txt", id.name(), REF_COLS, REF_ROWS), &buffer_styles(&buf));
        }
    }
}

#[test]
fn load_golden_shows_compute_columns() {
    let t = buffer_text(&render_buffer(&vm(GlyphSet::Full), &Theme::huddy(), REF_COLS, REF_ROWS));
    let plot: Vec<&str> = t.lines().filter(|l| l.contains("┤")).collect();
    assert!(plot.iter().any(|l| l.contains('█') || l.contains('▄')), "no columns in the plots: {plot:?}");
    assert!(fixture().snap.gpu_busy_pct.unwrap_or(0.0) >= 50.0, "load fixture is not under load");
}

#[test]
fn golden_text_and_styles_per_theme_and_glyph_set() {
    for (g, suffix) in [(GlyphSet::Full, ""), (GlyphSet::Basic, "_basic")] {
        let v = vm(g);
        for id in ThemeId::ALL {
            let buf = render_buffer(&v, &Theme::new(id, ColorMode::TrueColor), REF_COLS, REF_ROWS);
            check(&format!("node01_{}_{}x{}{suffix}.txt", id.name(), REF_COLS, REF_ROWS), &buffer_text(&buf));
            check(&format!("node01_{}_{}x{}{suffix}.styles.txt", id.name(), REF_COLS, REF_ROWS), &buffer_styles(&buf));
        }
    }
}

#[test]
fn themes_change_colours_only() {
    for g in [GlyphSet::Full, GlyphSet::Basic] {
        let v = vm(g);
        let texts: Vec<String> = ThemeId::ALL.iter().map(|&id| buffer_text(&render_buffer(&v, &Theme::new(id, ColorMode::TrueColor), REF_COLS, REF_ROWS))).collect();
        assert_eq!(texts[0], texts[1]);
        assert_eq!(texts[0], texts[2]);
    }
}

#[test]
fn reference_strings_present() {
    let fx = fixture();
    let t = buffer_text(&render_buffer(&vm(GlyphSet::Full), &Theme::huddy(), REF_COLS, REF_ROWS));
    let s = &fx.snap;
    let temp = s.gpu_temp_c.map(|c| format!("{c:.0}C")).unwrap_or_else(|| "--C".into());
    let used_g = s.mem_used_bytes.map(|u| ((u >> 20) as f32 / 1024.0).round() as u64).unwrap();
    let status = format!("GPU {temp} {} | {used_g}/{}G | 27.4 t/s", s.thermal.unwrap().short(), s.mem_total_bytes.unwrap() >> 30);
    for want in [
        "SwarmHUD", "Qwen3.5-4B / SWARM #1 DOCTOR", " SIM: runtime, swarm ", status.as_str(), "10.77.0.11:8080 | CTX 1184/32K",
        "F1:HUD", "F2:APPS", "F3:sysmon", "FOCUS:CHAT", "■ INFERRING",
        "CHAT :: Qwen3.5-4B-MLX-4bit", "32K | EFF:OFF | TOOLS:OFF", " TRANSCRIPT SIM ", "Swarm>", "Qwen3.5>",
        "GPU HUD :: nvtop (Apple M1)", "GPU 0 :: Apple M1", "CORES: 8 GPU", "PCIe : ", "ARCH : ", "PSTAT: ", "TEMP : ",
        "GPU COMPUTE UTIL (NVTOP)", "CORE ", "GR: ACTIVE", "QMD TENSOR GRAPH SIM",
        "UNIFIED MEMORY (16 GB)", "VRAM ", "USED : ", "FREE : ", "(16K PAGES)", "WTS 2.3G", "KV 32K", "IMMA+ACT+GSP SIM",
        "INFERENCE & CONTEXT", " SIM ", "PEAK 31.2", "tok/s", "TOKS : 1184 / 32768 (-- KV)", "GEN  : 198 tok | TURNS: 3", "27.4 tok/s", "GR: ACTIVE  ¦  QMD TENSOR GRAPH", "┌─ GPU COMPUTE UTIL (NVTOP) ─", "100┤", "   0┤",
        "RING-0 RUNTIME", " NET SIM ", "HOST : arm64 macOS 27.2.1 (userland)", "| 32K NATIVE", "KV   : -- (SIM)",
        "I/O  : Ghostty 128x40 + TTY", "NET: TB 10.77.0.11 LIVE CRC 0fb6e337 HEALTHY",
        "TAB:Switch Focus", "/reset /clear /effort /tools /apps /net /help",
    ] {
        assert!(t.contains(want), "missing {want:?}");
    }
    assert_eq!(window_title(&vm(GlyphSet::Full)), "NODE 01 · DOCTOR · SwarmHUD (M1 · 10.77.0.11)");
}

/// Taller grid: 128x44 golden (HUDdy, full and basic glyphs). The 1-row gaps between the boxes appear here.
#[test]
fn golden_128x44_huddy() {
    for (g, suffix) in [(GlyphSet::Full, ""), (GlyphSet::Basic, "_basic")] {
        let buf = render_buffer(&golden_view_sized(&fixture(), g, REF_COLS, 44), &Theme::huddy(), REF_COLS, 44);
        check(&format!("node01_huddy_{}x44{suffix}.txt", REF_COLS), &buffer_text(&buf));
        check(&format!("node01_huddy_{}x44{suffix}.styles.txt", REF_COLS), &buffer_styles(&buf));
    }
}
