//! S10 Pass 16 integration tests:
//! 1. Default operational launch mode resolution & local engine auto-attach.
//! 2. btop-style Settings & Control modal render, navigation, inline Proceed? [y/n], byte-identical when closed.
//! 3. Live S10 network status replaces stale 10.77.0.11:8080 and NET: OFFLINE while unprovisioned stays golden-identical.

use swarmhud::hud_cfg::{
    apply_s10_net, load_defaults, load_engine_conf, load_local_net_conf, parse_s10_status_json,
    resolve_launch_mode, save_defaults, HudDefaults, LaunchMode, LocalNetConf,
};
use swarmhud::menu::{MenuAction, MenuEvent, MenuState};
use swarmhud::{
    buffer_text, golden_fixture_path, golden_view_sized, render_buffer, submit_live, Effect,
    Fixture, UiState, REF_COLS, REF_ROWS,
};
use swarmhud_tui::{GlyphSet, Key, Theme};

fn base_vm() -> swarmhud_tui::ViewModel {
    let p = golden_fixture_path();
    let fx = Fixture::parse(&std::fs::read_to_string(&p).unwrap(), &p.display().to_string());
    golden_view_sized(&fx, GlyphSet::Full, REF_COLS, REF_ROWS)
}

#[test]
fn settings_modal_renders_cleanly_and_closed_hud_is_byte_identical() {
    let vm_closed = base_vm();
    let theme = Theme::huddy();
    let ref_txt = buffer_text(&render_buffer(&vm_closed, &theme, REF_COLS, REF_ROWS));

    let mut st = MenuState {
        open: true,
        fleet_rows: vec![
            "  alphapro  Doctor  TB    STEADY  peers_alive=2  verified (HMAC-SHA256)".into(),
            "  airhub    Witness TB    STEADY  peers_alive=2  verified (HMAC-SHA256)".into(),
            "  airclient Owner   WIFI  STEADY  peers_alive=2  verified (HMAC-SHA256)".into(),
        ],
        fleet_targets: vec!["alphapro".into(), "airhub".into(), "airclient".into()],
        ..Default::default()
    };
    let mut vm_open = vm_closed.clone();
    vm_open.menu = Some(st.to_modal(LaunchMode::Mlx, true, true, true));
    let open_txt = buffer_text(&render_buffer(&vm_open, &theme, REF_COLS, REF_ROWS));
    assert!(open_txt.contains("SWARMHUD SETTINGS & CONTROL (F4)"));
    assert!(open_txt.contains("Local Engine: Start"));
    assert!(open_txt.contains("FLEET STATUS INSPECTOR"));
    assert!(open_txt.contains("Save Defaults (hud-defaults.conf)"));

    // Select Save Defaults -> Enter -> inline Proceed? [y/n] prompt renders
    assert!(open_txt.contains("Remote Logs: View"));
    assert!(open_txt.contains("Model-Fit Advisor (llmfit)"));
    st.selected = 5;
    assert_eq!(st.handle_key(Key::Enter, LaunchMode::Mlx), MenuEvent::Execute(MenuAction::ViewRemoteLogs { node: "alphapro".into() }));
    st.selected = 6;
    assert_eq!(st.handle_key(Key::Enter, LaunchMode::Mlx), MenuEvent::Execute(MenuAction::ViewModelFit));
    st.selected = 10;
    assert_eq!(st.handle_key(Key::Enter, LaunchMode::Mlx), MenuEvent::Handled);
    vm_open.menu = Some(st.to_modal(LaunchMode::Mlx, true, true, true));
    let cf_txt = buffer_text(&render_buffer(&vm_open, &theme, REF_COLS, REF_ROWS));
    assert!(cf_txt.contains("Proceed? [y/n]"), "{cf_txt}");
    assert!(!cf_txt.contains("Type exactly"));

    // Confirm with 'y' -> returns Execute(SaveDefaults)
    assert_eq!(st.handle_key(Key::Char('y'), LaunchMode::Mlx), MenuEvent::Execute(MenuAction::SaveDefaults));

    // Close modal -> HUD is 100% byte-identical to locked reference
    assert_eq!(st.handle_key(Key::Esc, LaunchMode::Mlx), MenuEvent::Close);
    vm_open.menu = None;
    let after_txt = buffer_text(&render_buffer(&vm_open, &theme, REF_COLS, REF_ROWS));
    assert_eq!(after_txt, ref_txt);
}

#[test]
fn slash_menu_and_settings_open_modal() {
    let mut ui = UiState::default();
    assert_eq!(submit_live("/menu", &mut ui, "NET TB", false), Effect::OpenMenu);
    assert_eq!(submit_live("/settings", &mut ui, "NET TB", false), Effect::OpenMenu);
}

#[test]
fn live_s10_net_replaces_stale_ip_and_offline_row() {
    let mut vm = base_vm();
    let cfg = LocalNetConf {
        host: "airclient".into(),
        ip: "192.0.2.45".into(),
        http_port: 18453,
        peers_total: 2,
        all_hosts: vec!["alphapro".into(), "airhub".into(), "airclient".into()],
        role: Some("Owner".into()),
    };
    let body = r#"{"status":{"host":"airclient","live":{"link":"WIFI","peers_alive":["alphapro","airhub"],"health":"HEALTHY"}},"hmac":"deadbeef"}"#;
    let snap = parse_s10_status_json(body, &cfg).unwrap();
    apply_s10_net(&mut vm, &snap);

    let txt = buffer_text(&render_buffer(&vm, &Theme::huddy(), REF_COLS, REF_ROWS));
    assert!(txt.contains("192.0.2.45:18453"), "top bar should show real IP:port");
    assert!(!txt.contains("10.77.0.11:8080"), "stale 10.77.0.11:8080 must be replaced");
    assert!(txt.contains("NET: ONLINE 192.0.2.45 WIFI 2/2 HMAC"), "NET row should show live peer state");
    assert!(!txt.contains("OFFLINE 10.77.0.11 DOWN"), "stale OFFLINE row must be replaced");
}

#[test]
fn config_loading_and_bare_launch_resolution_from_temp_home() {
    let dir = std::env::temp_dir().join(format!("swarmhud-p16-it-{}", std::process::id()));
    let cdir = dir.join(".config").join("swarmhud");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&cdir).unwrap();
    std::fs::write(cdir.join("node-s8.conf"), "mac=AirClient\nroles=Owner\n").unwrap();
    std::fs::write(cdir.join("engine-s10.conf"), "engine_port=18430\nengine_cmd=/bin/true\n").unwrap();
    std::fs::write(
        cdir.join("fleet-s10-peers.txt"),
        "alphapro 198.51.100.2:18450 - 192.0.2.105:18452 198.51.100.2:18453\nairhub 198.51.100.4:18450 - 192.0.2.28:18452 198.51.100.4:18453\nairclient - - 192.0.2.45:18452 192.0.2.45:18453\n",
    )
    .unwrap();

    let ec = load_engine_conf(&dir);
    assert!(ec.configured && ec.port == 18430);
    let nc = load_local_net_conf(&dir).unwrap();
    assert_eq!(nc.host, "airclient");
    assert_eq!(nc.ip, "192.0.2.45");
    assert_eq!(nc.http_port, 18453);
    assert_eq!(nc.peers_total, 2);

    let def = load_defaults(&dir);
    let (eng, sim) = resolve_launch_mode(None, false, false, None, &def, &ec);
    assert!(eng.is_some() && !sim);

    // Save Sim default and verify bare launch honors it
    let d2 = HudDefaults { mode: Some(LaunchMode::Sim), auto_attach: false, live_poll: true, ..Default::default() };
    save_defaults(&dir, &d2).unwrap();
    let (eng2, sim2) = resolve_launch_mode(None, false, false, None, &load_defaults(&dir), &ec);
    assert!(eng2.is_none() && sim2);

    let _ = std::fs::remove_dir_all(&dir);
}
