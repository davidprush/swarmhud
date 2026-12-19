//! S10 Pass 20: selectable chat timestamps, chat transcript scrolling, remote reply model label / newlines.
use swarmhud::{buffer_text, golden_fixture_path, golden_view, render_buffer, stamp_chat_lines, chat_scroll, Fixture, REF_COLS, REF_ROWS};
use swarmhud::hud_cfg::{load_defaults, save_defaults, HudDefaults};
use swarmhud_tui::{ChatLine, Tag, Theme, TsFormat};

fn fixture() -> Fixture {
    let text = std::fs::read_to_string(golden_fixture_path()).expect("fixture");
    Fixture::parse(&text, "golden")
}

#[test]
fn p20_timestamp_formats_all_four() {
    assert_eq!(TsFormat::default(), TsFormat::Off);
    assert_eq!(TsFormat::Off.format((17, 32)), "");
    assert_eq!(TsFormat::Hhmm.format((17, 32)), "1732");
    assert_eq!(TsFormat::Hhmm.format((5, 2)), "0502");
    assert_eq!(TsFormat::H24.format((17, 32)), "17:32");
    assert_eq!(TsFormat::H24.format((5, 2)), "05:02");
    assert_eq!(TsFormat::H12.format((17, 32)), "5:32p");
    assert_eq!(TsFormat::H12.format((0, 5)), "12:05a");
    assert_eq!(TsFormat::H12.format((12, 0)), "12:00p");
    for (s, f) in [("off", TsFormat::Off), ("hhmm", TsFormat::Hhmm), ("24h", TsFormat::H24), ("12h", TsFormat::H12)] {
        assert_eq!(TsFormat::parse(s), Some(f));
        assert_eq!(f.label(), s);
    }
    assert_eq!(TsFormat::parse("bogus"), None);
    assert_eq!(TsFormat::Off.next().next().next().next(), TsFormat::Off);
}

#[test]
fn p20_timestamps_defaults_round_trip_0600_and_default_off() {
    let dir = std::env::temp_dir().join(format!("swarmhud-p20-ts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(load_defaults(&dir).chat_timestamps, TsFormat::Off);
    for f in [TsFormat::Hhmm, TsFormat::H24, TsFormat::H12, TsFormat::Off] {
        let d = HudDefaults { chat_timestamps: f, ..Default::default() };
        let p = save_defaults(&dir, &d).unwrap();
        assert!(std::fs::read_to_string(&p).unwrap().contains(&format!("chat_timestamps={}", f.label())));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(load_defaults(&dir).chat_timestamps, f);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p20_timestamps_off_keeps_golden_byte_exact_and_on_shows_prefix() {
    let fx = fixture();
    let base = golden_view(&fx, swarmhud_tui::GlyphSet::Full);
    assert_eq!(base.chat_ts, TsFormat::Off);
    assert_eq!(base.chat_scroll, 0);
    let before = buffer_text(&render_buffer(&base, &Theme::huddy(), REF_COLS, REF_ROWS));
    let mut off = base.clone();
    for l in off.chat.iter_mut() { l.hm = Some((17, 32)); }
    let after = buffer_text(&render_buffer(&off, &Theme::huddy(), REF_COLS, REF_ROWS));
    assert_eq!(before, after, "timestamps off must ignore stored times");
    let mut on = off.clone();
    on.chat_ts = TsFormat::Hhmm;
    let txt = buffer_text(&render_buffer(&on, &Theme::huddy(), REF_COLS, REF_ROWS));
    assert!(txt.contains("1732 "), "timestamp prefix missing");
    assert_ne!(txt, before);
}

#[test]
fn p20_stamp_records_creation_time_once() {
    let mut log = vec![ChatLine::new("You> ", Tag::Amber, "hello", Tag::Text)];
    assert_eq!(log[0].hm, None);
    stamp_chat_lines(&mut log);
    let first = log[0].hm.expect("stamped");
    assert!(first.0 < 24 && first.1 < 60);
    log[0].hm = Some((1, 2));
    stamp_chat_lines(&mut log);
    assert_eq!(log[0].hm, Some((1, 2)), "existing stamp is never recomputed");
}

#[test]
fn p20_scroll_offset_helpers_clamp_and_snap() {
    assert_eq!(chat_scroll::up(0, 5), 5);
    assert_eq!(chat_scroll::up(5, 5), 10);
    assert_eq!(chat_scroll::down(10, 5), 5);
    assert_eq!(chat_scroll::down(3, 5), 0);
    assert_eq!(chat_scroll::down(0, 5), 0);
    assert_eq!(chat_scroll::bottom(), 0);
    assert!(chat_scroll::top() > 1000);
    assert_eq!(chat_scroll::up(usize::MAX, 5), usize::MAX);
}

#[test]
fn p20_scroll_keys_map_and_up_down_stay_history() {
    use swarmhud_tui::{map_key, Action, Key};
    assert_eq!(map_key(Key::PageUp), Action::ScrollPageUp);
    assert_eq!(map_key(Key::PageDown), Action::ScrollPageDown);
    assert_eq!(map_key(Key::ShiftUp), Action::ScrollLineUp);
    assert_eq!(map_key(Key::ShiftDown), Action::ScrollLineDown);
    assert_eq!(map_key(Key::Home), Action::ScrollTop);
    assert_eq!(map_key(Key::End), Action::ScrollBottom);
    assert_eq!(map_key(Key::Up), Action::HistoryPrev);
    assert_eq!(map_key(Key::Down), Action::HistoryNext);
}

#[test]
fn p20_scroll_render_changes_only_when_scrolled_and_shows_indicator() {
    let fx = fixture();
    let mut vm = golden_view(&fx, swarmhud_tui::GlyphSet::Full);
    for i in 0..80 {
        vm.chat.push(ChatLine::new("Swarm> ", Tag::Accent, &format!("scroll test line {i}"), Tag::Text));
    }
    let bottom = buffer_text(&render_buffer(&vm, &Theme::huddy(), REF_COLS, REF_ROWS));
    assert!(bottom.contains("scroll test line 79"));
    assert!(!bottom.contains("[SCROLLED"));
    vm.chat_scroll = 20;
    let up = buffer_text(&render_buffer(&vm, &Theme::huddy(), REF_COLS, REF_ROWS));
    assert_ne!(bottom, up);
    assert!(!up.contains("scroll test line 79"), "older rows should be visible");
    assert!(up.contains("[SCROLLED +20 / End]"), "{up}");
    // Huge offset clamps to the top without panicking.
    vm.chat_scroll = chat_scroll::top();
    let top = buffer_text(&render_buffer(&vm, &Theme::huddy(), REF_COLS, REF_ROWS));
    assert!(top.contains("[SCROLLED"));
    // End / new prompt -> bottom
    vm.chat_scroll = chat_scroll::bottom();
    assert_eq!(buffer_text(&render_buffer(&vm, &Theme::huddy(), REF_COLS, REF_ROWS)), bottom);
}

#[test]
fn p20_multiline_remote_reply_renders_on_separate_rows() {
    let fx = fixture();
    let mut vm = golden_view(&fx, swarmhud_tui::GlyphSet::Full);
    vm.chat.push(ChatLine::new("Qwen3.5-4B (via peer-b)> ", Tag::Accent, "Here are the options:\n1. First item\n2. Second item", Tag::Text));
    let txt = buffer_text(&render_buffer(&vm, &Theme::huddy(), REF_COLS, REF_ROWS));
    let rows: Vec<&str> = txt.lines().collect();
    let r1 = rows.iter().position(|r| r.contains("1. First item")).expect("first item row");
    let r2 = rows.iter().position(|r| r.contains("2. Second item")).expect("second item row");
    assert_eq!(r2, r1 + 1);
    assert!(rows[r1 - 1].contains("Here are the options:"));
    assert!(!txt.contains("options:1."));
}
