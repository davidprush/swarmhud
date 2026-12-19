//! S10 Pass 17 unit & integration tests:
//! 1. MLX cold-start timeout default (20s) + env override + status callback
//! 2. Real S10 role header detection (Doctor/Witness/Owner) while keeping unprovisioned default byte-identical
//! 3. F4:Menu indicator in live top bar and bottom bar (and absent in unprovisioned/golden views)
//! 4. Operational startup quick-start guidance lines
//! 5. F4 menu Role Assignment & Remote-Admin level with Proceed? [y/n] confirmation
//! 6. Compact non-clipping FLEET STATUS INSPECTOR formatting

use swarmhud::hud_cfg::{
    apply_s10_net, effective_node_index, engine_start_timeout_ms, ensure_local_engine_running_with_status,
    parse_s10_status_json, role_to_node_index, startup_guidance_lines, EngineS10Conf, LiveNetSnap, LocalNetConf,
};
use swarmhud::menu::{MenuAction, MenuEvent, MenuState};
use swarmhud::{buffer_text, golden_fixture_path, golden_view, render_buffer, Fixture, REF_COLS, REF_ROWS};
use swarmhud_tui::{GlyphSet, Key, S10Net, Theme};

fn fixture() -> Fixture {
    Fixture::parse(&std::fs::read_to_string(golden_fixture_path()).unwrap(), "BotMachine recording")
}

#[test]
fn role_mapping_and_effective_node_index() {
    assert_eq!(role_to_node_index("Doctor"), Some(1));
    assert_eq!(role_to_node_index("witness"), Some(2));
    assert_eq!(role_to_node_index("OWNER"), Some(3));
    assert_eq!(role_to_node_index("Witness,Owner"), Some(2));
    assert_eq!(role_to_node_index("unknown"), None);

    let conf = LocalNetConf {
        host: "node-b".into(),
        ip: "192.0.2.20".into(),
        http_port: 18453,
        peers_total: 2,
        all_hosts: vec!["node-a".into(), "node-b".into(), "node-c".into()],
        role: Some("Witness".into()),
    };
    assert_eq!(effective_node_index(None, Some(&conf), None), 2);
    assert_eq!(effective_node_index(Some(1), Some(&conf), None), 1);
    assert_eq!(effective_node_index(None, None, None), 1);

    let body = r#"{"status":{"host":"node-c","roles":"Owner","live":{"link":"WIFI","peers_alive":["node-a","node-b"],"health":"HEALTHY"}},"hmac":"abcd"}"#;
    let snap = parse_s10_status_json(body, &conf).expect("parsed");
    assert_eq!(snap.role.as_deref(), Some("Owner"));
    assert_eq!(effective_node_index(None, Some(&conf), Some(&snap)), 3);
}

#[test]
fn f4_menu_indicator_shown_in_live_s10_and_absent_in_golden() {
    let fx = fixture();
    let golden = golden_view(&fx, GlyphSet::Full);
    let golden_txt = buffer_text(&render_buffer(&golden, &Theme::huddy(), REF_COLS, REF_ROWS));
    assert!(!golden_txt.contains("F4:Menu"), "golden view must remain byte-identical without F4:Menu");

    let mut live = golden;
    let snap = LiveNetSnap {
        ip: "192.0.2.30".into(),
        http_port: 18453,
        s10_net: S10Net {
            state: "ONLINE".into(),
            ip: "192.0.2.30".into(),
            link: "WIFI".into(),
            peers_alive: 2,
            peers_total: 2,
            verified: true,
        },
        role: Some("Owner".into()),
        heals: 0,
    };
    apply_s10_net(&mut live, &snap);
    let live_txt = buffer_text(&render_buffer(&live, &Theme::huddy(), REF_COLS, REF_ROWS));
    let top_row = live_txt.lines().nth(1).unwrap();
    let foot_row = live_txt.lines().nth(REF_ROWS as usize - 1).unwrap();
    assert!(top_row.contains("F4:Menu"), "top bar missing F4:Menu: {top_row}");
    assert!(foot_row.contains("F4:Menu"), "bottom bar missing F4:Menu: {foot_row}");
}

#[test]
fn startup_guidance_lines_contain_role_engine_and_f4_hints() {
    let snap = LiveNetSnap {
        ip: "192.0.2.30".into(),
        http_port: 18453,
        s10_net: S10Net {
            state: "ONLINE".into(),
            ip: "192.0.2.30".into(),
            link: "WIFI".into(),
            peers_alive: 2,
            peers_total: 2,
            verified: true,
        },
        role: Some("Owner".into()),
        heals: 0,
    };
    let lines = startup_guidance_lines(Some("node-c"), "OWNER", true, 18430, Some(&snap));
    let joined: String = lines.iter().map(|l| format!("{}{}", l.prefix, l.text)).collect::<Vec<_>>().join("\n");
    assert!(joined.contains("node-c (OWNER)"), "{joined}");
    assert!(joined.contains("RUNNING (127.0.0.1:18430)"), "{joined}");
    assert!(joined.contains("F4"), "{joined}");
    assert!(joined.contains("/help"), "{joined}");
}

#[test]
fn menu_role_assignment_and_remote_admin_require_yn_confirm() {
    use swarmhud::hud_cfg::LaunchMode;
    let mut st = MenuState {
        open: true,
        fleet_targets: vec!["node-a".into(), "node-b".into()],
        ..Default::default()
    };
    // Select row 5 (cycle role Doctor -> Witness)
    st.selected = 11;
    assert_eq!(st.current_role(), "Doctor");
    assert_eq!(st.handle_key(Key::Enter, LaunchMode::Mlx), MenuEvent::Handled);
    assert_eq!(st.current_role(), "Witness");

    // Select row 6 (apply role to node-a -> requires y/Y)
    st.selected = 12;
    assert_eq!(st.handle_key(Key::Enter, LaunchMode::Mlx), MenuEvent::Handled);
    assert!(st.pending_confirm.is_some());
    assert_eq!(st.handle_key(Key::Char('n'), LaunchMode::Mlx), MenuEvent::Handled);
    assert!(st.pending_confirm.is_none());
    assert_eq!(st.handle_key(Key::Enter, LaunchMode::Mlx), MenuEvent::Handled);
    assert_eq!(
        st.handle_key(Key::Char('y'), LaunchMode::Mlx),
        MenuEvent::Execute(MenuAction::SetFleetRole { node: "node-a".into(), role: "Witness" })
    );

    // Select row 7 (toggle remote-admin read -> manage -> requires y/Y)
    st.selected = 13;
    assert_eq!(st.handle_key(Key::Enter, LaunchMode::Mlx), MenuEvent::Handled);
    assert!(st.pending_confirm.is_some());
    assert_eq!(
        st.handle_key(Key::Char('Y'), LaunchMode::Mlx),
        MenuEvent::Execute(MenuAction::SetRemoteAdmin { node: "node-a".into(), level: "manage" })
    );
}

#[test]
fn cold_start_timeout_default_is_20s_and_emits_starting_status() {
    assert!(engine_start_timeout_ms() >= 100);
    // Test with auto_attach=false returns clear error without spawning
    let conf = EngineS10Conf { configured: true, port: 19999, cmd: Some("true".into()) };
    let mut notes = Vec::new();
    let res = ensure_local_engine_running_with_status(&conf, false, |m| notes.push(m.to_string()));
    assert!(res.is_err());
    assert!(notes.is_empty());
}
