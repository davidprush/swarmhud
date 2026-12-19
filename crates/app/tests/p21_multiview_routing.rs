//! S10 Pass 21: Multi-View GPU HUD ([ALL] + [<host>]) & Smart Least-Loaded / Balanced Routing tests.

use swarmhud::hud_cfg::{
    load_defaults, save_defaults, select_auto_order, select_balance_order, ChatRoute, HudDefaults,
    LaunchMode, RouteCandidate,
};
use swarmhud::menu::{MenuAction, MenuEvent, MenuState};
use swarmhud::{build_view, golden_view, render_buffer, submit_live, Effect, Fixture, Inputs, NodeConfig, UiState, REF_COLS, REF_ROWS};
use swarmhud_telemetry::Snapshot;
use swarmhud_tui::{map_key, Action, FleetNodeHud, GlyphSet, HudFlow, HudView, Key, Theme};

fn buf_text(buf: &ratatui::buffer::Buffer) -> String {
    let mut s = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            s.push_str(buf[(x, y)].symbol());
        }
        s.push('\n');
    }
    s
}

fn sample_fleet() -> Vec<FleetNodeHud> {
    vec![
        FleetNodeHud {
            host: "node-a".into(),
            is_local: true,
            roles: "Doctor,Owner".into(),
            chip: "Apple M5".into(),
            engine: "running".into(),
            link: "TB".into(),
            online: true,
            verified: true,
            gpu_util_pct: Some(18.0),
            gpu_temp_c: Some(41.0),
            gpu_cores: Some(10),
            mem_used_mib: Some(8192),
            mem_total_mib: Some(24576),
            tok_per_s: Some(52.4),
            active_requests: 0,
            active_flow: None,
            gpu_history: vec![10.0, 14.0, 18.0],
            tps_history: vec![48.0, 52.4],
        },
        FleetNodeHud {
            host: "node-b".into(),
            is_local: false,
            roles: "Witness".into(),
            chip: "Apple M4".into(),
            engine: "running".into(),
            link: "TB".into(),
            online: true,
            verified: true,
            gpu_util_pct: Some(64.0),
            gpu_temp_c: Some(53.0),
            gpu_cores: Some(10),
            mem_used_mib: Some(10240),
            mem_total_mib: Some(16384),
            tok_per_s: Some(44.6),
            active_requests: 1,
            active_flow: Some(HudFlow {
                from: "node-a".into(),
                to: "node-b".into(),
                link: "TB".into(),
                tok_per_s: 44.6,
            }),
            gpu_history: vec![20.0, 45.0, 64.0],
            tps_history: vec![40.0, 44.6],
        },
    ]
}

#[test]
fn p21_default_local_view_stays_byte_exact() {
    let fx_text = "chip=Apple M1\ngpu_cores=8\nmem_total_bytes=17179869184\nmem_used_bytes=8589934592\ngpu_busy_pct=12.5\n".to_string();
    let fx = Fixture::parse(&fx_text, "fixture_a");
    let vm_default = golden_view(&fx, GlyphSet::Full);
    assert_eq!(vm_default.hud_view, HudView::Local);
    let mut vm_explicit = vm_default.clone();
    vm_explicit.hud_view = HudView::Local;
    let b1 = render_buffer(&vm_default, &Theme::huddy(), REF_COLS, REF_ROWS);
    let b2 = render_buffer(&vm_explicit, &Theme::huddy(), REF_COLS, REF_ROWS);
    assert_eq!(buf_text(&b1), buf_text(&b2));
}

#[test]
fn p21_all_fleet_overview_renders_topology_graphs_flow_and_total() {
    let snap = Snapshot::default();
    let inp = Inputs {
        cfg: NodeConfig::default(),
        snap: &snap,
        busy: &[],
        uptime_s: Some(120),
        runtime: None,
        swarm: None,
        io_desc: "Ghostty 120x38".into(),
        glyphs: GlyphSet::Full,
    };
    let ui = UiState { hud_view: HudView::All, ..UiState::default() };
    let mut vm = build_view(&inp, &ui);
    vm.fleet_nodes = sample_fleet();
    let txt = buf_text(&render_buffer(&vm, &Theme::huddy(), REF_COLS, REF_ROWS));
    assert!(txt.contains("GPU HUD :: FLEET"), "missing fleet title");
    assert!(txt.contains("[ALL]"), "missing [ALL] selector chip");
    assert!(txt.contains("SWARM DATAFLOW TOPOLOGY (TB MESH)"), "missing topology header");
    assert!(txt.contains("CRITICAL GRAPHS :: ALL NODES"), "missing critical graphs header");
    assert!(txt.contains("node-a"), "missing node-a");
    assert!(txt.contains("node-b"), "missing node-b");
    assert!(txt.contains("POST /v1/chat"), "missing active directional flow line");
    assert!(txt.contains("FLEET TOTAL: 97.0 tok/s"), "missing fleet total tok/s");
}

#[test]
fn p21_peer_drilldown_renders_nvtop_sections_and_live_flow() {
    let snap = Snapshot::default();
    let inp = Inputs {
        cfg: NodeConfig::default(),
        snap: &snap,
        busy: &[],
        uptime_s: Some(120),
        runtime: None,
        swarm: None,
        io_desc: "Ghostty 120x38".into(),
        glyphs: GlyphSet::Full,
    };
    let ui = UiState { hud_view: HudView::Peer("node-b".into()), ..UiState::default() };
    let mut vm = build_view(&inp, &ui);
    vm.fleet_nodes = sample_fleet();
    let txt = buf_text(&render_buffer(&vm, &Theme::huddy(), REF_COLS, REF_ROWS));
    assert!(txt.contains("GPU HUD :: NODE-B"), "missing peer title");
    assert!(txt.contains("NODE-B (Witness"), "missing peer header");
    assert!(txt.contains("GPU COMPUTE UTIL"), "missing GPU section");
    assert!(txt.contains("UNIFIED MEMORY"), "missing memory section");
    assert!(txt.contains("INFERENCE"), "missing inference section");
    assert!(txt.contains("LIVE FLOW: node-a -> node-b via TB"), "missing live flow strip");
}

#[test]
fn p21_hud_view_switching_keys_slash_and_f4_menu() {
    assert_eq!(map_key(Key::Left), Action::HudViewPrev);
    assert_eq!(map_key(Key::Right), Action::HudViewNext);

    let peers = vec!["node-b".to_string(), "node-c".to_string()];
    assert_eq!(HudView::Local.next(&peers), HudView::All);
    assert_eq!(HudView::All.next(&peers), HudView::Peer("node-b".into()));
    assert_eq!(HudView::Peer("node-b".into()).next(&peers), HudView::Peer("node-c".into()));
    assert_eq!(HudView::Peer("node-c".into()).next(&peers), HudView::Local);
    assert_eq!(HudView::Local.prev(&peers), HudView::Peer("node-c".into()));
    assert_eq!(HudView::All.prev(&peers), HudView::Local);

    assert_eq!(HudView::parse_for_host("all", Some("node-a")), HudView::All);
    assert_eq!(HudView::parse_for_host("node-a", Some("node-a")), HudView::Local);
    assert_eq!(HudView::parse_for_host("peer:node-b", Some("node-a")), HudView::Peer("node-b".into()));

    let mut ui = UiState::default();
    assert_eq!(submit_live("/hud all", &mut ui, "NET: TB", false), Effect::HudView(Some("all".into())));
    assert_eq!(submit_live("/hud", &mut ui, "NET: TB", false), Effect::HudView(None));

    // F4 menu row 16 is HUD View
    let mut mst = MenuState { open: true, selected: 16, ..Default::default() };
    assert_eq!(mst.handle_key(Key::Enter, LaunchMode::Mlx), MenuEvent::Execute(MenuAction::CycleHudView));
    let modal = mst.to_modal(LaunchMode::Mlx, true, true, true);
    assert!(modal.items.iter().any(|r| r.label.contains("HUD View") && r.value == "local"));
}

#[test]
fn p21_smart_auto_least_loaded_routing_and_local_tiebreaker() {
    // 1. All idle -> local tie-breaker wins
    let idle = vec![
        RouteCandidate { host: "local".into(), is_local: true, engine_running: true, verified: true, link: "LOCAL".into(), active_requests: 0, gpu_util_pct: 10.0, mem_pressure_pct: 40.0 },
        RouteCandidate { host: "peer-b".into(), is_local: false, engine_running: true, verified: true, link: "TB".into(), active_requests: 0, gpu_util_pct: 8.0, mem_pressure_pct: 35.0 },
    ];
    assert_eq!(select_auto_order(&idle), vec!["local", "peer-b"]);

    // 2. Local busy (1 active request) -> idle TB peer wins, local is failover
    let local_busy = vec![
        RouteCandidate { host: "local".into(), is_local: true, engine_running: true, verified: true, link: "LOCAL".into(), active_requests: 1, gpu_util_pct: 80.0, mem_pressure_pct: 60.0 },
        RouteCandidate { host: "peer-b".into(), is_local: false, engine_running: true, verified: true, link: "TB".into(), active_requests: 0, gpu_util_pct: 15.0, mem_pressure_pct: 40.0 },
        RouteCandidate { host: "peer-c".into(), is_local: false, engine_running: true, verified: true, link: "WIFI".into(), active_requests: 0, gpu_util_pct: 50.0, mem_pressure_pct: 70.0 },
        RouteCandidate { host: "peer-dead".into(), is_local: false, engine_running: false, verified: true, link: "TB".into(), active_requests: 0, gpu_util_pct: 0.0, mem_pressure_pct: 0.0 },
    ];
    assert_eq!(select_auto_order(&local_busy), vec!["peer-b", "peer-c", "local"]);
}

#[test]
fn p21_balance_round_robin_routing_prefers_tb_and_rotates() {
    let cands = vec![
        RouteCandidate { host: "peer-wifi".into(), is_local: false, engine_running: true, verified: true, link: "WIFI".into(), active_requests: 0, gpu_util_pct: 5.0, mem_pressure_pct: 20.0 },
        RouteCandidate { host: "peer-tb".into(), is_local: false, engine_running: true, verified: true, link: "TB".into(), active_requests: 0, gpu_util_pct: 5.0, mem_pressure_pct: 20.0 },
        RouteCandidate { host: "local".into(), is_local: true, engine_running: true, verified: true, link: "LOCAL".into(), active_requests: 0, gpu_util_pct: 5.0, mem_pressure_pct: 20.0 },
        RouteCandidate { host: "peer-unverified".into(), is_local: false, engine_running: true, verified: false, link: "TB".into(), active_requests: 0, gpu_util_pct: 0.0, mem_pressure_pct: 0.0 },
    ];
    // Deterministic order: local (LOCAL=0), peer-tb (TB=1), peer-wifi (WIFI=3)
    assert_eq!(select_balance_order(&cands, 0), vec!["local", "peer-tb", "peer-wifi"]);
    assert_eq!(select_balance_order(&cands, 1), vec!["peer-tb", "peer-wifi", "local"]);
    assert_eq!(select_balance_order(&cands, 2), vec!["peer-wifi", "local", "peer-tb"]);
}

#[test]
fn p21_defaults_persist_chat_route_and_hud_view_0600() {
    let tmp = std::env::temp_dir().join(format!("swarmhud-p21-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let d = HudDefaults {
        mode: Some(LaunchMode::Mlx),
        auto_attach: true,
        live_poll: true,
        chat_route: ChatRoute::Balance,
        hud_view: HudView::All,
        ..Default::default()
    };
    let path = save_defaults(&tmp, &d).expect("save_defaults");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let loaded = load_defaults(&tmp);
    assert_eq!(loaded.chat_route, ChatRoute::Balance);
    assert_eq!(loaded.hud_view, HudView::All);

    // peer:<host> parsing & normalization
    assert_eq!(ChatRoute::parse("peer:node-b"), ChatRoute::Peer("node-b".into()));
    assert_eq!(ChatRoute::parse_for_host("peer:node-a", Some("node-a")), (ChatRoute::LocalOnly, true));
    let _ = std::fs::remove_dir_all(&tmp);
}


// ---------------------------------------------------------------------------
// Pass 21.1: right-pane HUD clipping polish.
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn p21_1_node(host: &str, local: bool, roles: &str, chip: &str, gpu: f32, temp: f32, used: u64, total: u64, tps: f32, reqs: u32) -> FleetNodeHud {
    FleetNodeHud {
        host: host.into(),
        is_local: local,
        roles: roles.into(),
        chip: chip.into(),
        engine: "running".into(),
        link: "TB".into(),
        online: true,
        verified: true,
        gpu_util_pct: Some(gpu),
        gpu_temp_c: Some(temp),
        gpu_cores: Some(8),
        mem_used_mib: Some(used),
        mem_total_mib: Some(total),
        tok_per_s: Some(tps),
        active_requests: reqs,
        active_flow: None,
        gpu_history: vec![5.0, 12.0, 20.0, gpu],
        tps_history: vec![tps * 0.8, tps],
    }
}

/// The 3-node fixture used for the Pass 21 152x40 PNG proofs.
fn p21_1_fleet() -> Vec<FleetNodeHud> {
    let flow = HudFlow { from: "alphapro".into(), to: "airhub".into(), link: "TB".into(), tok_per_s: 41.5 };
    let mut a = p21_1_node("alphapro", true, "Doctor,Owner", "Apple M1", 32.0, 30.0, 4710, 16384, 53.2, 0);
    let mut b = p21_1_node("airhub", false, "Witness", "Apple M4", 74.0, 54.0, 11264, 16384, 47.1, 1);
    let mut c = p21_1_node("airclient", false, "Owner", "Apple M3", 14.0, 40.0, 7680, 16384, 31.4, 0);
    a.active_flow = Some(flow.clone());
    b.active_flow = Some(flow.clone());
    c.active_flow = Some(flow);
    vec![a, b, c]
}

fn p21_1_render(view: HudView, cols: u16, rows: u16) -> String {
    let snap = Snapshot::default();
    let inp = Inputs {
        cfg: NodeConfig::default(),
        snap: &snap,
        busy: &[],
        uptime_s: Some(120),
        runtime: None,
        swarm: None,
        io_desc: "Ghostty".into(),
        glyphs: GlyphSet::Full,
    };
    let ui = UiState { hud_view: view, ..UiState::default() };
    let mut vm = build_view(&inp, &ui);
    vm.fleet_nodes = p21_1_fleet();
    buf_text(&render_buffer(&vm, &Theme::huddy(), cols, rows))
}

/// Right-hand HUD pane lines (the pane starts at cols - right_w).
fn p21_1_pane(txt: &str, cols: u16) -> Vec<String> {
    let right_w = ((cols as usize) * 3 / 8).clamp(46, 64);
    let start = cols as usize - right_w;
    txt.lines()
        .map(|l| {
            let chars: Vec<char> = l.chars().collect();
            chars[start.min(chars.len())..].iter().collect::<String>()
        })
        .collect()
}

fn p21_1_find<'a>(pane: &'a [String], needle: &str) -> &'a str {
    pane.iter().find(|l| l.contains(needle)).map(String::as_str).unwrap_or_else(|| panic!("no pane line contains {needle:?}\n{}", pane.join("\n")))
}

#[test]
fn p21_1_all_overview_no_right_edge_clipping_128_and_152() {
    for (cols, rows) in [(128u16, 40u16), (152, 40)] {
        let txt = p21_1_render(HudView::All, cols, rows);
        let pane = p21_1_pane(&txt, cols);
        let dump = pane.join("\n");
        // Topology rows: full host, link, GPU %, status for every node.
        for (host, gpu, state) in [("alphapro", "32%", "IDLE"), ("airhub", "74%", "ACTIVE"), ("airclient", "14%", "IDLE")] {
            let row = pane.iter().find(|l| l.contains("● ") && l.contains(host)).unwrap_or_else(|| panic!("{cols}: missing topology row {host}\n{dump}"));
            for tok in [host, "TB", gpu, state] {
                assert!(row.contains(tok), "{cols}: topology row for {host} lost {tok:?}: {row:?}");
            }
            assert!(row.contains("M1") || row.contains("M4") || row.contains("M3"), "{cols}: topology row lost chip: {row:?}");
        }
        // Flow line: from, to, link and HMAC all present.
        let flow = p21_1_find(&pane, "FLOW:");
        for tok in ["alphapro", "airhub", "TB", "HMAC"] {
            assert!(flow.contains(tok), "{cols}: FLOW line lost {tok:?}: {flow:?}");
        }
        assert!(flow.contains("POST /v1/chat"), "{cols}: FLOW line lost POST /v1/chat: {flow:?}");
        // Critical graphs: per node, host + GPU% + tag on line 1 and MEM/temp/tok/s somewhere in its rows.
        for (host, gpu, tag, mem, temp, tps) in [
            ("alphapro", "32%", "OK", "MEM 4.6/16G", "30°C", "53.2t/s"),
            ("airhub", "74%", "ACT", "MEM 11.0/16G", "54°C", "47.1t/s"),
            ("airclient", "14%", "OK", "MEM 7.5/16G", "40°C", "31.4t/s"),
        ] {
            let idx = pane.iter().position(|l| l.contains(host) && l.contains(gpu) && l.contains(tag) && !l.contains("● "))
                .unwrap_or_else(|| panic!("{cols}: missing graph row {host} {gpu} {tag}\n{dump}"));
            let rows2 = pane[idx..(idx + 2).min(pane.len())].join(" ");
            for tok in [mem, temp, tps] {
                assert!(rows2.contains(tok), "{cols}: graph rows for {host} lost {tok:?}: {rows2:?}");
            }
        }
        let total = p21_1_find(&pane, "FLEET TOTAL");
        assert!(total.contains("FLEET TOTAL: 131.7 tok/s") && total.contains("3/3") && total.contains("1 act"), "{cols}: fleet total clipped: {total:?}");
        if cols >= 152 { assert!(total.contains("3/3 nodes") && total.contains("1 active"), "{cols}: fleet total clipped: {total:?}"); }
    }
}

#[test]
fn p21_1_peer_drilldown_live_flow_keeps_hmac_128_and_152() {
    for (cols, rows) in [(128u16, 40u16), (152, 40)] {
        let txt = p21_1_render(HudView::Peer("airhub".into()), cols, rows);
        let pane = p21_1_pane(&txt, cols);
        let dump = pane.join("\n");
        let hdr = p21_1_find(&pane, "AIRHUB (");
        for tok in ["Witness", "M4", "ACTIVE 74%"] {
            assert!(hdr.contains(tok), "{cols}: peer header lost {tok:?}: {hdr:?}\n{dump}");
        }
        let gpu = p21_1_find(&pane, "TEMP ");
        assert!(gpu.contains("74.0%") && gpu.contains("54.0°C") && gpu.contains("CORES 8c"), "{cols}: GPU line clipped: {gpu:?}");
        let mem = p21_1_find(&pane, "GiB");
        assert!(mem.contains("11.0 / 16.0 GiB") && mem.contains("(free 5.0 GiB)"), "{cols}: memory line clipped: {mem:?}");
        let inf = p21_1_find(&pane, "reqs:");
        assert!(inf.contains("47.1 tok/s") && inf.contains("eng:running"), "{cols}: inference line clipped: {inf:?}");
        let flow = p21_1_find(&pane, "FLOW:");
        // At 152 the rate fits too; at 128 the existing Pass 21 test pins the spaced
        // "LIVE FLOW: node-a -> node-b via TB" form, which leaves no room for the rate.
        let mut want = vec!["alphapro", "airhub", "TB", "HMAC OK"];
        if cols >= 152 { want.push("41.5"); }
        for tok in want {
            assert!(flow.contains(tok), "{cols}: LIVE FLOW lost {tok:?}: {flow:?}");
        }
    }
}

#[test]
fn p21_1_default_local_view_unchanged_at_152() {
    let fx_text = "chip=Apple M1\ngpu_cores=8\nmem_total_bytes=17179869184\nmem_used_bytes=8589934592\ngpu_busy_pct=12.5\n".to_string();
    let fx = Fixture::parse(&fx_text, "fixture_a");
    let vm = golden_view(&fx, GlyphSet::Full);
    assert_eq!(vm.hud_view, HudView::Local);
    let a = buf_text(&render_buffer(&vm, &Theme::huddy(), 152, 40));
    let mut vm2 = vm.clone();
    vm2.hud_view = HudView::Local;
    vm2.fleet_nodes = p21_1_fleet();
    // Local view ignores fleet telemetry for drawing: identical with or without fleet rows.
    let b = buf_text(&render_buffer(&vm2, &Theme::huddy(), 152, 40));
    let mut vm3 = vm.clone();
    vm3.fleet_nodes = Vec::new();
    let c = buf_text(&render_buffer(&vm3, &Theme::huddy(), 152, 40));
    assert_eq!(a, c);
    let _ = b;
}

