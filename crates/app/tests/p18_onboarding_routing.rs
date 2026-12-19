//! S10 Pass 18 integration tests: guided first-run onboarding (swarmhud init),
//! /route & F4 Chat Routing persistence, deduplicated Swarm> state transition events,
//! and Option C golden-render preservation.

use std::io::Cursor;

use swarmhud::hud_cfg::{
    config_dir, load_defaults, save_defaults, ChatRoute, HudDefaults, LaunchMode, LiveNetSnap,
    ChatHistory, SwarmEventTracker, CHAT_HISTORY_MAX,
};
use swarmhud::init::{is_unconfigured, run_wizard};
use swarmhud::menu::{MenuAction, MenuEvent, MenuState};
use swarmhud::{submit_live, Effect, UiState};
use swarmhud_tui::{Key, S10Net};

#[test]
fn p18_init_standalone_and_skip_when_provisioned() {
    let dir = std::env::temp_dir().join(format!("swarmhud-p18-it-sa-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    assert!(is_unconfigured(&dir));

    let cfg = config_dir(&dir);
    let input = "1\n2\n1\n18430\n\nmy-mac\ny\n";
    let mut r = Cursor::new(input.as_bytes());
    let mut out = Vec::new();
    assert!(run_wizard(&cfg, Some(&dir), &mut r, &mut out).unwrap());
    assert!(!is_unconfigured(&dir));

    // Verify 0600 permissions and no hardcoded hostnames/IPs/user paths
    for f in ["hud-defaults.conf", "engine-s10.conf", "node-s8.conf", "remote-admin.conf"] {
        let p = cfg.join(f);
        let body = std::fs::read_to_string(&p).unwrap();
        assert!(!body.contains("AlphaPro") && !body.contains("AirHub") && !body.contains("AirClient"));
        assert!(!body.contains("192.168.86."));
        assert!(!body.contains("/Users/david"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p18_slash_route_and_f4_chat_routing_persist() {
    let mut ui = UiState::default();
    assert_eq!(submit_live("/route", &mut ui, "NET TB", true), Effect::Route(None));
    assert_eq!(submit_live("/route local", &mut ui, "NET TB", true), Effect::Route(Some("local".into())));
    assert_eq!(submit_live("/route auto", &mut ui, "NET TB", true), Effect::Route(Some("auto".into())));
    assert_eq!(submit_live("/route peer-b", &mut ui, "NET TB", true), Effect::Route(Some("peer-b".into())));

    // F4 menu row 14 is Chat Routing
    let mut st = MenuState { open: true, selected: 14, chat_route: ChatRoute::Auto, ..Default::default() };
    assert_eq!(st.handle_key(Key::Enter, LaunchMode::Mlx), MenuEvent::Execute(MenuAction::CycleChatRoute));
    let modal = st.to_modal(LaunchMode::Mlx, true, true, true);
    assert!(modal.items.iter().any(|r| r.label.contains("Chat Routing") && r.value.contains("auto")));

    // Persistence in hud-defaults.conf (0600)
    let dir = std::env::temp_dir().join(format!("swarmhud-p18-it-rt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let d = HudDefaults { mode: Some(LaunchMode::Mlx), auto_attach: true, live_poll: true, chat_route: ChatRoute::Peer("peer-b".into()), ..Default::default() };
    let p = save_defaults(&dir, &d).unwrap();
    assert_eq!(load_defaults(&dir).chat_route, ChatRoute::Peer("peer-b".into()));
    assert!(std::fs::read_to_string(p).unwrap().contains("chat_route=peer-b"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p18_swarm_events_deduplicated_on_real_transitions() {
    let mk = |peers: usize, link: &str, heals: u64| LiveNetSnap {
        ip: "192.0.2.1".into(),
        http_port: 18453,
        s10_net: S10Net { state: "ONLINE".into(), ip: "192.0.2.1".into(), link: link.into(), peers_alive: peers, peers_total: 2, verified: true },
        role: Some("Doctor".into()),
        heals,
    };
    let mut tr = SwarmEventTracker::default();
    assert!(tr.update(&mk(2, "TB", 0)).is_empty());
    assert!(tr.update(&mk(2, "TB", 0)).is_empty());
    // 1-tick & 2-tick transient link jitter emits 0 link switched events
    assert!(tr.update(&mk(2, "WIFI", 0)).is_empty());
    assert!(tr.update(&mk(2, "TB", 0)).is_empty());
    assert!(tr.update(&mk(2, "ETH", 0)).is_empty());
    assert!(tr.update(&mk(2, "ETH", 0)).is_empty());
    assert!(tr.update(&mk(2, "TB", 0)).is_empty());
    // Pass 20: peer drop and link switch both require 3 consecutive ticks
    assert!(tr.update(&mk(1, "WIFI", 0)).is_empty());
    assert!(tr.update(&mk(1, "WIFI", 0)).is_empty());
    let e1 = tr.update(&mk(1, "WIFI", 0));
    assert_eq!(e1.len(), 2, "{e1:?}");
    assert!(e1[0].contains("2 -> 1"));
    let e_sw = vec![e1[1].clone()];
    assert_eq!(e_sw, vec!["link switched: TB -> WIFI"]);
    assert!(tr.update(&mk(1, "WIFI", 0)).is_empty());
    assert!(tr.update(&mk(1, "WIFI", 0)).is_empty());
    assert!(tr.update(&mk(1, "WIFI", 0)).is_empty());
    let e2 = tr.update(&mk(1, "WIFI", 2));
    assert_eq!(e2, vec!["self-heal completed (heals=2)"]);
}

#[test]
fn p19_self_route_and_chat_history_integration() {
    // Self-route normalization & F4 cycle exclusion
    let (r, was_self) = ChatRoute::parse_for_host("alpha-node", Some("alpha-node"));
    assert!(was_self);
    assert_eq!(r, ChatRoute::LocalOnly);
    let hosts = vec!["alpha-node".into(), "beta-node".into()];
    assert_eq!(ChatRoute::LocalOnly.next_for_host(&hosts, Some("alpha-node")), ChatRoute::Peer("beta-node".into()));
    assert_eq!(ChatRoute::Peer("beta-node".into()).next_for_host(&hosts, Some("alpha-node")), ChatRoute::Auto);
    assert_eq!(ChatRoute::Peer("alpha-node".into()).normalize_for_host(Some("alpha-node")), ChatRoute::LocalOnly);

    // Chat history Up/Down + draft + 200 cap + 0600 persistence
    let mut hist = ChatHistory::default();
    hist.push("/route beta-node");
    hist.push("/route beta-node");
    hist.push("Say hello in 5 words");
    assert_eq!(hist.entries().len(), 2);
    assert_eq!(hist.up("typing..."), Some("Say hello in 5 words".into()));
    assert_eq!(hist.up("ignored"), Some("/route beta-node".into()));
    assert_eq!(hist.down(), Some("Say hello in 5 words".into()));
    assert_eq!(hist.down(), Some("typing...".into()));
    for i in 0..210 { hist.push(&format!("cmd-{i}")); }
    assert_eq!(hist.entries().len(), CHAT_HISTORY_MAX);
    let dir = std::env::temp_dir().join(format!("swarmhud-p19-it-hist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let p = hist.save_to_dir(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(ChatHistory::load_from_dir(&dir).entries(), hist.entries());
    let _ = std::fs::remove_dir_all(&dir);
}
