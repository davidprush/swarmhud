//! S5: the HUD NET line shows the active link with the existing tokens only, and defaults are untouched.

use swarmhud::{apply_link, buffer_styles, buffer_text, golden_fixture_path, golden_view, golden_view_sized, link_from_log, parse_link, render_buffer, Fixture, REF_COLS, REF_ROWS};
use swarmhud_transport::LinkKind;
use swarmhud_tui::{GlyphSet, Theme};

fn fixture() -> Fixture {
    let p = golden_fixture_path();
    Fixture::parse(&std::fs::read_to_string(&p).unwrap(), &p.display().to_string())
}

fn net_row(link: Option<Option<LinkKind>>) -> String { net_row_at(link, REF_COLS) }

fn net_row_at(link: Option<Option<LinkKind>>, cols: u16) -> String {
    let mut vm = golden_view_sized(&fixture(), GlyphSet::Full, cols, REF_ROWS);
    if let Some(l) = link { apply_link(&mut vm, l); }
    let text = buffer_text(&render_buffer(&vm, &Theme::huddy(), cols, REF_ROWS));
    let row = text.lines().find(|l| l.contains("NET: ")).unwrap().to_string();
    row[row.find("NET: ").unwrap()..].trim_end_matches(['│', ' ']).to_string()
}

#[test]
fn net_line_uses_existing_tokens_for_every_link_state() {
    assert_eq!(net_row(None), "NET: TB 10.77.0.11 LIVE CRC 0fb6e337 HEALTHY", "default (golden) row unchanged");
    assert_eq!(net_row(Some(Some(LinkKind::Thunderbolt))), net_row(None), "--link tb is the golden row");
    // S5-NET-CRC-DROP: at 128x40 the full ETH/WIFI rows would truncate HEALTHY, so the "CRC " label is dropped.
    assert_eq!(net_row(Some(Some(LinkKind::Ethernet))), "NET: ETH 10.77.0.11 LIVE 0fb6e337 HEALTHY");
    assert_eq!(net_row(Some(Some(LinkKind::WiFi))), "NET: WIFI 10.77.0.11 LIVE 0fb6e337 HEALTHY");
    assert_eq!(net_row(Some(None)), "NET: OFFLINE 10.77.0.11 DOWN CRC -------- --", "the locked --no-sim OFFLINE tokens");
}

#[test]
fn link_names_and_link_logs_parse() {
    assert_eq!(parse_link("TB"), Some(Some(LinkKind::Thunderbolt)));
    assert_eq!(parse_link("eth"), Some(Some(LinkKind::Ethernet)));
    assert_eq!(parse_link("WiFi"), Some(Some(LinkKind::WiFi)));
    assert_eq!(parse_link("offline"), Some(None));
    assert_eq!(parse_link("usb"), None);
    let log = "0 HUD ETH\n0 CARRIER link=TB up\n0 HUD TB\n13150 HUD WIFI\n13300 HUD OFFLINE\n13400 SWITCH peer=2 from=OFFLINE to=WIFI reason=Recover\n";
    assert_eq!(link_from_log(log), Some(None));
    assert_eq!(link_from_log("1 HUD WIFI\n"), Some(Some(LinkKind::WiFi)));
    assert_eq!(link_from_log("no hud lines"), None);
}

#[test]
fn eth_and_wifi_keep_the_crc_label_when_the_row_fits() {
    assert_eq!(net_row_at(Some(Some(LinkKind::Ethernet)), 131), "NET: ETH 10.77.0.11 LIVE CRC 0fb6e337 HEALTHY");
    assert_eq!(net_row_at(Some(Some(LinkKind::WiFi)), 131), "NET: WIFI 10.77.0.11 LIVE 0fb6e337 HEALTHY", "WIFI needs one more column");
    for cols in [140, 150, 160] {
        assert_eq!(net_row_at(Some(Some(LinkKind::Ethernet)), cols), "NET: ETH 10.77.0.11 LIVE CRC 0fb6e337 HEALTHY", "{cols}");
        assert_eq!(net_row_at(Some(Some(LinkKind::WiFi)), cols), "NET: WIFI 10.77.0.11 LIVE CRC 0fb6e337 HEALTHY", "{cols}");
        assert_eq!(net_row_at(Some(Some(LinkKind::Thunderbolt)), cols), "NET: TB 10.77.0.11 LIVE CRC 0fb6e337 HEALTHY", "{cols}");
    }
}

#[test]
fn tb_and_offline_rows_are_byte_identical_to_s5_and_dropping_never_truncates() {
    // TB: the whole 128x40 buffer (text and styles) equals the default golden view's.
    let fx = fixture();
    let base = render_buffer(&golden_view(&fx, GlyphSet::Full), &Theme::huddy(), REF_COLS, REF_ROWS);
    let mut vm = golden_view(&fx, GlyphSet::Full);
    apply_link(&mut vm, Some(LinkKind::Thunderbolt));
    let tb = render_buffer(&vm, &Theme::huddy(), REF_COLS, REF_ROWS);
    assert_eq!(buffer_text(&tb), buffer_text(&base));
    assert_eq!(buffer_styles(&tb), buffer_styles(&base));
    // OFFLINE keeps its label at every width (the rule only applies to ETH and WIFI).
    for cols in [128, 131, 140] { assert_eq!(net_row_at(Some(None), cols), "NET: OFFLINE 10.77.0.11 DOWN CRC -------- --", "{cols}"); }
    // Health is never truncated for ETH/WIFI from 128 columns up.
    for cols in 128..=160 {
        for k in [LinkKind::Ethernet, LinkKind::WiFi] { assert!(net_row_at(Some(Some(k)), cols).ends_with(" HEALTHY"), "{cols} {k:?}"); }
    }
}
