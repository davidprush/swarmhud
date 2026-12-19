//! S3-POLISH-2..5 (David approved at 7:52 PM ET, 2026-12-16): muted "OFF" for the inactive app slot, footer F3
//! label matches the top bar, F2 title shows the real app range, and "--" as the chat model with no engine
//! (8:11 PM ET follow-up: the top bar's model tag is "--" in no-engine views too).

use swarmhud::{buffer_text, build_view, golden_fixture_path, golden_view, render_buffer, Fixture, Inputs, NodeConfig, UiState, REF_COLS, REF_ROWS};
use swarmhud_tui::render::{apps_title, foot_left};
use swarmhud_tui::{Focus, GlyphSet, Tab, Theme, ThemeId, ViewModel};

fn fixture() -> Fixture { Fixture::parse(&std::fs::read_to_string(golden_fixture_path()).unwrap(), "BotMachine recording") }

fn sim_view(tab: Tab) -> ViewModel {
    let mut vm = golden_view(&fixture(), GlyphSet::Full);
    vm.tab = tab;
    vm.focus = Focus::App;
    vm
}

/// Text and foreground colour of the first cell of the first match of needle.
fn find(vm: &ViewModel, theme: &Theme, needle: &str) -> Option<(u16, u16, ratatui::style::Color)> {
    let buf = render_buffer(vm, theme, REF_COLS, REF_ROWS);
    let text = buffer_text(&buf);
    for (y, line) in text.lines().enumerate() {
        if let Some(cx) = line.find(needle) {
            let x = line[..cx].chars().count() as u16;
            return Some((x, y as u16, buf[(x, y as u16)].fg));
        }
    }
    None
}

#[test]
fn inactive_app_slot_is_muted_off_in_f2_and_f3() {
    for id in [ThemeId::Huddy, ThemeId::Matrix, ThemeId::Fault] {
        let theme = Theme::new(id, swarmhud_tui::ColorMode::TrueColor);
        let f2 = sim_view(Tab::Apps);
        let t2 = buffer_text(&render_buffer(&f2, &theme, REF_COLS, REF_ROWS));
        assert!(t2.contains("[1] [C] sysmon  OFF") && !t2.contains("READY"), "{t2}");
        assert_eq!(find(&f2, &theme, "sysmon  OFF").map(|_| ()), Some(()));
        let (x, y, _) = find(&f2, &theme, "sysmon  OFF").unwrap();
        let buf = render_buffer(&f2, &theme, REF_COLS, REF_ROWS);
        assert_eq!(buf[(x + 8, y)].fg, theme.p.muted, "OFF uses the theme's muted token");
        let f3 = sim_view(Tab::App);
        let t3 = buffer_text(&render_buffer(&f3, &theme, REF_COLS, REF_ROWS));
        assert!(t3.contains("APP :: sysmon [C] [OFF]") && !t3.contains("[LIVE]"), "{t3}");
        assert_eq!(find(&f3, &theme, "[OFF]").unwrap().2, theme.p.muted);
    }
    let mut active = sim_view(Tab::Apps);
    // S8d: the live wording needs real slot values (see tests/s8d_slot.rs).
    swarmhud::apply_slot(&mut active, Some(swarmhud_tui::LiveSlot { bank: 'A', generation: 1, crc32: 0xaddd_3577, forward_pass: 2501, reverse_pass: 2501 }));
    assert!(buffer_text(&render_buffer(&active, &Theme::huddy(), REF_COLS, REF_ROWS)).contains("sysmon  READY"));
}

#[test]
fn footer_f3_label_matches_the_top_bar_tab() {
    let vm = sim_view(Tab::Hud);
    let t = buffer_text(&render_buffer(&vm, &Theme::huddy(), REF_COLS, REF_ROWS));
    let top = t.lines().nth(1).unwrap();
    let foot = t.lines().nth(REF_ROWS as usize - 1).unwrap();
    assert!(top.contains("F3:sysmon") && foot.contains("F3:sysmon  ESC:Chat") && !foot.contains("F3:App"), "{foot}");
    assert_eq!(foot_left("sysmon"), "TAB:Switch Focus  F1:HUD  F2:Apps  F3:sysmon  ESC:Chat");
    assert!(swarmhud::HELP[1].contains("F3 sysmon"));
}

#[test]
fn f2_title_shows_the_real_app_range() {
    assert_eq!(apps_title(1), "APPS :: RAM-FS [1 / Enter]");
    assert_eq!(apps_title(3), "APPS :: RAM-FS [1-3 / Enter]");
    assert_eq!(apps_title(0), "APPS :: RAM-FS [no apps]");
    let t = buffer_text(&render_buffer(&sim_view(Tab::Apps), &Theme::huddy(), REF_COLS, REF_ROWS));
    assert!(t.contains("APPS :: RAM-FS [1 / Enter]") && !t.contains("[1-9"), "{t}");
}

#[test]
fn no_engine_chat_title_is_dashes_and_sim_keeps_its_model() {
    let fx = fixture();
    let inp = Inputs { cfg: NodeConfig::default(), snap: &fx.snap, busy: &fx.busy, uptime_s: Some(13), runtime: None, swarm: None, io_desc: "TTY".into(), glyphs: GlyphSet::Full };
    let t = buffer_text(&render_buffer(&build_view(&inp, &UiState::default()), &Theme::huddy(), REF_COLS, REF_ROWS));
    assert!(t.contains("CHAT :: -- ") && !t.contains("CHAT :: Qwen"), "{t}");
    let sim = buffer_text(&render_buffer(&golden_view(&fx, GlyphSet::Full), &Theme::huddy(), REF_COLS, REF_ROWS));
    assert!(sim.contains("CHAT :: Qwen3.5-4B-MLX-4bit"));
}

#[test]
fn no_engine_top_bar_shows_dashes_not_the_spec_model() {
    let fx = fixture();
    let inp = Inputs { cfg: NodeConfig::default(), snap: &fx.snap, busy: &fx.busy, uptime_s: Some(13), runtime: None, swarm: None, io_desc: "TTY".into(), glyphs: GlyphSet::Full };
    let vm = build_view(&inp, &UiState::default());
    assert_eq!(vm.model_short, "--");
    let t = buffer_text(&render_buffer(&vm, &Theme::huddy(), REF_COLS, REF_ROWS));
    let top: Vec<&str> = t.lines().take(2).collect();
    assert!(top.iter().all(|l| !l.contains("Qwen3.5-4B")), "{top:?}");
    assert!(top[0].contains("SwarmHUD   -- / SWARM #1 DOCTOR"), "{top:?}");
    let sim = golden_view(&fx, GlyphSet::Full);
    assert_eq!(sim.model_short, "Qwen3.5-4B", "views with a runtime keep the model tag");
    let st = buffer_text(&render_buffer(&sim, &Theme::huddy(), REF_COLS, REF_ROWS));
    assert!(st.lines().take(2).any(|l| l.contains("Qwen3.5-4B")));
}
