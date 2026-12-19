//! S10b remote-admin tests.
use swarmhud_fit::{assess, FitConfig, HwInputs, DEFAULT_MODEL, OPT_IN_9B_MLX};
use swarmhud_heal::cluster::RoleSet;
use swarmhud_remote_admin::sim::SimNet;
use swarmhud_remote_admin::*;

const KEY: [u8; 32] = [7u8; 32];
const T0: u64 = 1_000_000;
const HOSTS: [&str; 6] = ["alphapro", "airhub", "airclient", "botmachine", "node5", "node6"];

fn boot(h: &str) -> u64 { 0xB000 + h.len() as u64 }
fn swarm(n: usize, manage: bool) -> (SimNet, Vec<Commander>) {
    let hosts = &HOSTS[..n];
    let mut net = SimNet::default();
    let mut cmds = Vec::new();
    for h in hosts {
        let others: Vec<&str> = hosts.iter().copied().filter(|o| o != h).collect();
        let mut t = Target::new(h, boot(h), KEY, RoleSet::parse("Witness").unwrap(), &others);
        if manage { t.policy.mode = RemoteAdminMode::Manage; }
        t.fit = Some(assess(h, &HwInputs { chip: Some("Apple M1".into()), mem_total_bytes: 16 << 30, mem_available_bytes: None, gpu_wired_limit_bytes: None }, &FitConfig::default()));
        net.add(t);
        cmds.push(Commander::new(h, 0xC000 + h.len() as u64, KEY, &others));
    }
    (net, cmds)
}
fn stop(c: &mut Commander, dst: &str, net: &SimNet, now: u64) -> SignedCommand {
    let a = Action::StopEngine; let p = a.phrase(dst).unwrap();
    c.issue(dst, net.t(dst).boot, a, Some(&p), now, 30_000).unwrap()
}
fn confirmed(o: &Outcome) -> &Receipt { match o { Outcome::Confirmed { receipt, .. } => receipt, x => panic!("not confirmed: {x:?}") } }

#[test]
fn read_only_by_default_allows_reads_refuses_every_mutation() {
    let (mut net, mut c) = swarm(2, false);
    let a = &mut c[0];
    for act in [Action::Status, Action::Roles, Action::EngineState, Action::CurrentModel, Action::FitReport] {
        let sc = a.issue("airhub", boot("airhub"), act.clone(), None, T0, 30_000).unwrap();
        let r = confirmed(&a.send(&mut net, &sc, T0)).clone();
        assert_eq!(r.status, 200, "{act:?}");
    }
    let sc = a.issue("airhub", boot("airhub"), Action::FitReport, None, T0, 30_000).unwrap();
    let r = confirmed(&a.send(&mut net, &sc, T0)).clone();
    assert!(r.result.contains("\"advisory_only\":true") && r.result.contains(DEFAULT_MODEL));
    let muts = [Action::Drain, Action::StartEngine, Action::StopEngine, Action::RestartEngine,
        Action::SwitchModel { model: OPT_IN_9B_MLX.into(), make_default: false }, Action::ChangeRoles { roles: RoleSet::parse("Owner").unwrap() }, Action::UndoRoleChange];
    net.confirm.insert("airhub".into(), "CHANGE SWARMHUD ROLES ON AIRHUB TO OWNER".into());
    for act in muts {
        let p = act.phrase("airhub").unwrap();
        let sc = a.issue("airhub", boot("airhub"), act.clone(), Some(&p), T0, 30_000).unwrap();
        match a.send(&mut net, &sc, T0) { Outcome::Refused { status: 403, reason, .. } => assert!(reason.contains("not opted in"), "{reason}"), o => panic!("{act:?} {o:?}") }
    }
    let t = net.t("airhub");
    assert_eq!(t.side_effects, 0);
    assert_eq!(t.engine, EngineState::Running);
    assert_eq!(t.audit.entries().filter(|e| e.rec.decision.contains("not opted in")).count(), 7);
    assert!(t.status_json().contains("\"remote_admin\":\"read\""));
}

#[test]
fn logs_need_log_sharing_and_are_tail_limited_and_redacted() {
    let (mut net, mut c) = swarm(2, false);
    let secret_hex = swarmhud_signing::sha::hex(&KEY);
    {
        let t = net.t_mut("airhub");
        for i in 0..500 { t.log(&format!("line {i} ok")); }
        t.log(&format!("loaded swarm key={secret_hex}"));
        t.log("password: hunter2 token=abc123 Authorization:Bearer-xyz");
        t.log(&format!("raw {secret_hex} end"));
    }
    let a = &mut c[0];
    let sc = a.issue("airhub", boot("airhub"), Action::Logs { lines: 10 }, None, T0, 30_000).unwrap();
    match a.send(&mut net, &sc, T0) { Outcome::Refused { status: 403, reason, .. } => assert!(reason.contains("log sharing off")), o => panic!("{o:?}") }
    net.t_mut("airhub").policy.log_sharing = true;
    let sc = a.issue("airhub", boot("airhub"), Action::Logs { lines: 10_000 }, None, T0, 30_000).unwrap();
    let r = confirmed(&a.send(&mut net, &sc, T0)).clone();
    assert_eq!(r.result.matches("\",\"").count() + 1, LOG_TAIL_MAX);
    assert!(!r.result.contains(&secret_hex) && !r.result.contains("hunter2") && !r.result.contains("abc123") && !r.result.contains("Bearer-xyz"));
    assert!(r.result.contains("key=[redacted]") && r.result.contains("raw [redacted] end"));
    assert_eq!(net.t("airhub").side_effects, 0);
}

#[test]
fn forged_unenrolled_expired_wrong_target_boot_mismatch_refused() {
    let (mut net, mut c) = swarm(3, true);
    let p = Action::StopEngine.phrase("airhub").unwrap();
    // forged: signed with another key
    let mut evil = Commander::new("alphapro", 1, [9u8; 32], &["airhub"]);
    let sc = evil.issue("airhub", boot("airhub"), Action::StopEngine, Some(&p), T0, 30_000).unwrap();
    assert!(matches!(evil.send(&mut net, &sc, T0), Outcome::Refused { status: 401, ref reason, .. } if reason.contains("forged")));
    // tampered bytes
    let mut sc = stop(&mut c[0], "airhub", &net, T0);
    let s = String::from_utf8(sc.bytes.clone()).unwrap().replace("stop_engine", "drain");
    sc.bytes = s.into_bytes();
    assert_eq!(net.t_mut("airhub").handle(&sc.bytes, Link::Thunderbolt, T0, None).status, 401);
    // unenrolled source with the right key
    let mut stranger = Commander::new("mediaserver", 2, KEY, &["airhub"]);
    let sc = stranger.issue("airhub", boot("airhub"), Action::StopEngine, Some(&p), T0, 30_000).unwrap();
    assert!(matches!(stranger.send(&mut net, &sc, T0), Outcome::Refused { status: 403, ref reason, .. } if reason.contains("unenrolled")));
    // expired
    let sc = stop(&mut c[0], "airhub", &net, T0);
    assert!(matches!(c[0].send(&mut net, &sc, T0 + 31_000), Outcome::Refused { status: 401, ref reason, .. } if reason == "expired"));
    // wrong target: bytes for airhub delivered to airclient
    let sc = stop(&mut c[0], "airhub", &net, T0);
    assert_eq!(net.t_mut("airclient").handle(&sc.bytes, Link::Ethernet, T0, None).status, 421);
    // boot mismatch: target rebooted after the command was built
    let sc = stop(&mut c[0], "airhub", &net, T0);
    net.t_mut("airhub").reboot(0xDEAD);
    match c[0].send(&mut net, &sc, T0) { Outcome::Refused { status: 409, reason, .. } => assert!(reason.contains("not confirmed")), o => panic!("{o:?}") }
    // malformed
    assert_eq!(net.t_mut("airhub").handle(b"garbage", Link::WiFi, T0, None).status, 400);
    assert_eq!(net.t("airhub").side_effects, 0);
    assert_eq!(net.t("airhub").engine, EngineState::Running);
    assert!(net.t("airhub").audit.verify_chain().is_ok());
}

#[test]
fn replay_stale_conflict_and_exact_retry_cached_receipt() {
    let (mut net, mut c) = swarm(2, true);
    let sc1 = stop(&mut c[0], "airhub", &net, T0);
    let r1 = confirmed(&c[0].send(&mut net, &sc1, T0)).clone();
    assert_eq!(r1.result, "stopped");
    assert_eq!(net.t("airhub").side_effects, 1);
    // exact retry: identical bytes -> cached signed receipt, no second effect
    let again = net.t_mut("airhub").handle(&sc1.bytes, Link::Ethernet, T0 + 5, None);
    assert!(again.cached);
    assert_eq!(Receipt::verify(&KEY, again.receipt.as_ref().unwrap()).unwrap(), r1);
    assert_eq!(net.t("airhub").side_effects, 1);
    // conflicting bytes on the same counter (re-signed with a different expiry)
    let mut cmd = sc1.command.clone(); cmd.expires_at_ms += 1;
    let r = net.t_mut("airhub").handle(&sign(&KEY, &cmd), Link::Thunderbolt, T0, None);
    assert_eq!((r.status, r.decision.contains("conflicting")), (401, true));
    // next command, then the old one again -> stale
    let sc2 = c[0].issue("airhub", boot("airhub"), Action::Status, None, T0, 30_000).unwrap();
    confirmed(&c[0].send(&mut net, &sc2, T0));
    let r = net.t_mut("airhub").handle(&sc1.bytes, Link::Thunderbolt, T0, None);
    assert_eq!((r.status, r.decision.as_str()), (401, "replay:stale counter"));
    // idempotent: stop when already stopped
    let sc3 = stop(&mut c[0], "airhub", &net, T0);
    assert_eq!(confirmed(&c[0].send(&mut net, &sc3, T0)).result, "already stopped");
    assert_eq!(net.t("airhub").side_effects, 1);
    // old source boot cannot reopen the lane
    let mut old = sc3.command.clone(); old.src_boot = 1; old.counter = 99; old.issued_at_ms = T0 - 1;
    let r = net.t_mut("airhub").handle(&sign(&KEY, &old), Link::Thunderbolt, T0, None);
    assert_eq!(r.status, 401);
}

#[test]
fn failover_mid_command_resends_identical_bytes_runs_at_most_once() {
    let (mut net, mut c) = swarm(3, true);
    // Thunderbolt: delivered but reply lost; Ethernet down; Wi-Fi answers with the cached receipt.
    net.drop_reply.insert(("airhub".into(), Link::Thunderbolt));
    net.down.insert(("airhub".into(), Link::Ethernet));
    let sc = stop(&mut c[0], "airhub", &net, T0);
    let o = c[0].send(&mut net, &sc, T0);
    match &o { Outcome::Confirmed { receipt, link } => { assert_eq!(*link, Link::WiFi); assert_eq!(receipt.result, "stopped"); } x => panic!("{x:?}") }
    let att: Vec<_> = net.attempts.iter().filter(|a| a.0 == "airhub").collect();
    assert_eq!(att.len(), 3);
    assert!(att.iter().all(|a| a.2 == sc.bytes), "identical bytes on every link");
    assert_eq!(net.t("airhub").side_effects, 1);
    assert_eq!(c[0].counter("airhub"), 1);
    assert!(net.t("airhub").audit.entries().any(|e| e.rec.decision.contains("cached receipt") && e.rec.link == "wifi"));
    assert!(c[0].audit.entries().any(|e| e.rec.decision == "sent, no receipt" && e.rec.link == "thunderbolt"));
}

#[test]
fn no_receipt_is_unknown_then_status_read_never_reissued() {
    let (mut net, mut c) = swarm(2, true);
    for l in Link::ORDER { net.drop_reply.insert(("airhub".into(), l)); }
    let sc = stop(&mut c[0], "airhub", &net, T0);
    match c[0].send(&mut net, &sc, T0) {
        Outcome::Unknown { target_status: Some(s) } => assert!(s.contains("\"engine\":\"stopped\"")),
        o => panic!("{o:?}"),
    }
    assert_eq!(net.t("airhub").side_effects, 1);
    let stops = net.attempts.iter().filter(|a| String::from_utf8_lossy(&a.2).contains("action=stop_engine")).count();
    assert_eq!(stops, 3, "same stop bytes on 3 links, never a new stop counter");
    assert!(net.attempts.iter().filter(|a| String::from_utf8_lossy(&a.2).contains("action=stop_engine")).all(|a| a.2 == sc.bytes));
    // no reply at all, status unreadable too
    let (mut net2, mut c2) = swarm(2, true);
    let sc = stop(&mut c2[0], "airhub", &net2, T0);
    for l in Link::ORDER { net2.drop_reply.insert(("airhub".into(), l)); }
    net2.down.insert(("airhub".into(), Link::Ethernet)); net2.down.insert(("airhub".into(), Link::WiFi));
    let o = c2[0].send(&mut net2, &sc, T0);
    assert!(matches!(o, Outcome::Unknown { .. }));
}

#[test]
fn offline_refuses_without_queueing_and_never_drains_on_link_loss() {
    let (mut net, mut c) = swarm(3, true);
    net.offline.insert("airhub".into());
    let a = Action::Drain; let p = a.phrase("airhub").unwrap();
    let sc = c[0].issue("airhub", boot("airhub"), a, Some(&p), T0, 30_000).unwrap();
    assert_eq!(c[0].send(&mut net, &sc, T0), Outcome::Offline);
    net.offline.clear();
    let before = net.attempts.len();
    let sc2 = c[0].issue("airhub", boot("airhub"), Action::EngineState, None, T0 + 1, 30_000).unwrap();
    let r = confirmed(&c[0].send(&mut net, &sc2, T0 + 1)).clone();
    assert_eq!(r.result, "{\"engine\":\"running\"}");
    assert_eq!(net.attempts.len(), before + 1, "nothing queued was flushed");
    assert_eq!(net.t("airhub").side_effects, 0);
    assert!(c[0].audit.entries().any(|e| e.rec.decision == "offline" && e.rec.result == "not queued"));
    assert_eq!(c[0].issue("mediaserver", 1, Action::Status, None, T0, 30_000), Err(IssueError::NotAPeer));
}

#[test]
fn phrase_gates_on_commanding_mac_and_target() {
    let (mut net, mut c) = swarm(2, true);
    assert!(matches!(c[0].issue("airhub", boot("airhub"), Action::StopEngine, Some("stop it"), T0, 30_000), Err(IssueError::PhraseMismatch { .. })));
    assert!(matches!(c[0].issue("airhub", boot("airhub"), Action::StopEngine, None, T0, 30_000), Err(IssueError::PhraseMismatch { .. })));
    assert_eq!(c[0].counter("airhub"), 0, "refused issue uses no counter");
    // hand-built command without the phrase is refused by the target
    let mut sc = stop(&mut c[0], "airhub", &net, T0);
    sc.command.phrase = String::new();
    let r = net.t_mut("airhub").handle(&sign(&KEY, &sc.command), Link::Thunderbolt, T0, None);
    assert_eq!(r.status, 403);
    // role change: refused without the typed phrase on the target, accepted with it, undo needs its own phrase
    let roles = RoleSet::parse("owner,doctor").unwrap();
    let act = Action::ChangeRoles { roles };
    let p = act.phrase("airhub").unwrap();
    assert_eq!(p, "CHANGE SWARMHUD ROLES ON AIRHUB TO OWNER,DOCTOR");
    let sc = c[0].issue("airhub", boot("airhub"), act.clone(), Some(&p), T0, 30_000).unwrap();
    assert!(matches!(c[0].send(&mut net, &sc, T0), Outcome::Refused { status: 428, .. }));
    net.confirm.insert("airhub".into(), "CHANGE SWARMHUD ROLES ON AIRHUB TO OWNER".into());
    let sc = c[0].issue("airhub", boot("airhub"), act.clone(), Some(&p), T0, 30_000).unwrap();
    assert!(matches!(c[0].send(&mut net, &sc, T0), Outcome::Refused { status: 428, .. }));
    assert_eq!(net.t("airhub").roles, RoleSet::parse("Witness").unwrap());
    net.confirm.insert("airhub".into(), p.clone());
    let sc = c[0].issue("airhub", boot("airhub"), act, Some(&p), T0, 30_000).unwrap();
    assert_eq!(confirmed(&c[0].send(&mut net, &sc, T0)).result, "roles now Owner,Doctor");
    let u = Action::UndoRoleChange; let up = u.phrase("airhub").unwrap();
    assert_eq!(up, "UNDO SWARMHUD ROLE CHANGE ON AIRHUB");
    let sc = c[0].issue("airhub", boot("airhub"), u.clone(), Some(&up), T0, 30_000).unwrap();
    assert!(matches!(c[0].send(&mut net, &sc, T0), Outcome::Refused { status: 428, .. }));
    net.confirm.insert("airhub".into(), up.clone());
    let sc = c[0].issue("airhub", boot("airhub"), u, Some(&up), T0, 30_000).unwrap();
    assert_eq!(confirmed(&c[0].send(&mut net, &sc, T0)).result, "roles restored to Witness");
    assert_eq!(net.t("airhub").role_undo_depth(), 0);
}

#[test]
fn switch_model_keeps_default_unless_explicit() {
    let (mut net, mut c) = swarm(2, true);
    let send = |c: &mut Commander, net: &mut SimNet, a: Action| { let p = a.phrase("airhub").unwrap(); let sc = c.issue("airhub", boot("airhub"), a, Some(&p), T0, 30_000).unwrap(); c.send(net, &sc, T0) };
    let o = send(&mut c[0], &mut net, Action::SwitchModel { model: OPT_IN_9B_MLX.into(), make_default: false });
    assert!(confirmed(&o).result.contains("default unchanged"));
    assert_eq!((net.t("airhub").current_model.as_str(), net.t("airhub").default_model.as_str()), (OPT_IN_9B_MLX, DEFAULT_MODEL));
    assert!(matches!(send(&mut c[0], &mut net, Action::SwitchModel { model: "evil/model".into(), make_default: false }), Outcome::Refused { status: 400, .. }));
    let o = send(&mut c[0], &mut net, Action::SwitchModel { model: DEFAULT_MODEL.into(), make_default: false });
    confirmed(&o);
    assert_eq!(net.t("airhub").default_model, DEFAULT_MODEL);
    let o = send(&mut c[0], &mut net, Action::SwitchModel { model: OPT_IN_9B_MLX.into(), make_default: true });
    assert!(confirmed(&o).result.contains("default now"));
    assert_eq!(net.t("airhub").default_model, OPT_IN_9B_MLX);
}

#[test]
fn engine_commands_idempotent() {
    let (mut net, mut c) = swarm(2, true);
    let mut run = |a: Action| { let p = a.phrase("airhub").unwrap(); let sc = c[0].issue("airhub", boot("airhub"), a, Some(&p), T0, 30_000).unwrap(); confirmed(&c[0].send(&mut net, &sc, T0)).result.clone() };
    assert_eq!(run(Action::StartEngine), "already running");
    assert_eq!(run(Action::Drain), "draining");
    assert_eq!(run(Action::Drain), "already draining");
    assert_eq!(run(Action::StopEngine), "stopped");
    assert_eq!(run(Action::Drain), "engine stopped: nothing to drain");
    assert_eq!(run(Action::RestartEngine), "restarted");
    assert_eq!(run(Action::StartEngine), "already running");
    assert_eq!(net.t("airhub").side_effects, 3);
}

#[test]
fn audit_chain_rotation_and_no_secrets() {
    let mut log = AuditLog::new(8);
    let secret = swarmhud_signing::sha::hex(&KEY);
    for i in 0..20u64 {
        log.append(AuditRecord { time_ms: i, src: "alphapro".into(), dst: "airhub".into(), action: "logs".into(), args: format!("key={secret}"),
            decision: "accepted".into(), result: format!("password: hunter{i} {secret}"), receipt_id: "abcd".into(), link: "wifi".into() });
    }
    assert_eq!(log.len(), 8);
    assert_eq!(log.dropped, 12);
    assert_eq!(log.capacity(), 8);
    assert_eq!(log.entries().next().unwrap().seq, 13);
    assert!(log.verify_chain().is_ok());
    let d = log.dump();
    assert!(!d.contains(&secret) && !d.contains("hunter1"));
    log.entry_mut_for_test(3).unwrap().rec.result = "edited".into();
    assert_eq!(log.verify_chain(), Err(16));
    // the real target and commander logs never hold the swarm key or tags
    let (mut net, mut c) = swarm(2, true);
    for i in 0..300 { let sc = c[0].issue("airhub", boot("airhub"), Action::Status, None, T0 + i, 30_000).unwrap(); confirmed(&c[0].send(&mut net, &sc, T0 + i)); }
    let t = net.t("airhub");
    assert_eq!(t.audit.len(), AUDIT_CAPACITY);
    assert!(t.audit.verify_chain().is_ok() && c[0].audit.verify_chain().is_ok());
    for d in [t.audit.dump(), c[0].audit.dump()] { assert!(!d.contains(&secret) && !d.contains("tag=")); }
}

#[test]
fn policy_from_conf_fails_closed() {
    assert_eq!(TargetPolicy::from_conf(""), TargetPolicy::default());
    assert_eq!(TargetPolicy::from_conf("remote_admin=manage\nlog_sharing=true\n"), TargetPolicy { mode: RemoteAdminMode::Manage, log_sharing: true });
    assert_eq!(TargetPolicy::from_conf("remote_admin=MANAGE\nlog_sharing=yes").mode, RemoteAdminMode::ReadOnly);
    assert!(!TargetPolicy::from_conf("log_sharing=yes").log_sharing);
}

#[test]
fn wire_roundtrip_and_strict_parse() {
    let (net, mut c) = swarm(2, true);
    let a = Action::SwitchModel { model: OPT_IN_9B_MLX.into(), make_default: true };
    let p = a.phrase("airhub").unwrap();
    let sc = c[0].issue("airhub.local", net.t("airhub").boot, a, Some(&p), T0, 999_999).unwrap();
    assert_eq!(sc.command.expires_at_ms - sc.command.issued_at_ms, MAX_TTL_MS);
    let (canon, tag) = split_tag(&sc.bytes).unwrap();
    assert_eq!(tag, command_tag(&KEY, canon));
    assert_eq!(parse_command(canon).unwrap(), sc.command);
    assert!(parse_command(&[canon, b"extra=1\n"].concat()).is_none());
    assert!(Action::parse("logs", "lines=5;x=1").is_none());
    assert!(Action::parse("switch_model", "model=a;b;make_default=true").is_none());
}

#[test]
fn single_mac_has_no_peers_and_status_still_renders() {
    let (mut net, mut c) = swarm(1, false);
    assert_eq!(c[0].peers().count(), 0);
    assert_eq!(c[0].issue("airhub", 1, Action::Status, None, T0, 30_000), Err(IssueError::NotAPeer));
    let s = net.t("alphapro").status_json();
    assert!(s.contains("\"remote_admin\":\"read\"") && s.contains("\"fit\":{") && s.contains("\"audit_len\":0"));
    assert!(net.attempts.is_empty());
    let _ = &mut net;
}

#[test]
fn cluster_sizes_1_2_3_4_6_every_node_commands_every_other() {
    for n in [1usize, 2, 3, 4, 6] {
        // read-only swarm: every pair reads status; every mutation refused
        let (mut net, mut cs) = swarm(n, false);
        let mut t = T0;
        for c in cs.iter_mut() {
            let peers: Vec<String> = c.peers().cloned().collect();
            for p in &peers {
                t += 1;
                let sc = c.issue(p, net.t(p).boot, Action::Status, None, t, 30_000).unwrap();
                assert!(confirmed(&c.send(&mut net, &sc, t)).result.contains(&format!("\"host\":\"{p}\"")));
                let sc = stop(c, p, &net, t);
                assert!(matches!(c.send(&mut net, &sc, t), Outcome::Refused { status: 403, .. }));
            }
        }
        assert!(net.targets.values().all(|x| x.side_effects == 0 && x.engine == EngineState::Running), "n={n}");
        // managed swarm with Thunderbolt down everywhere: the first node stops every other node exactly once,
        // retries are cached, and every audit chain verifies.
        let (mut net, mut cs) = swarm(n, true);
        for h in &HOSTS[..n] { net.down.insert((h.to_string(), Link::Thunderbolt)); }
        let peers: Vec<String> = cs[0].peers().cloned().collect();
        for p in &peers {
            let sc = stop(&mut cs[0], p, &net, T0);
            assert_eq!(confirmed(&cs[0].send(&mut net, &sc, T0)).result, "stopped");
            assert!(matches!(cs[0].send(&mut net, &sc, T0 + 1), Outcome::Confirmed { link: Link::Ethernet, .. }));
        }
        for (h, x) in &net.targets {
            let want = if h == HOSTS[0] { (0, EngineState::Running) } else { (1, EngineState::Stopped) };
            assert_eq!((x.side_effects, x.engine), want, "n={n} {h}");
            assert!(x.audit.verify_chain().is_ok());
        }
        assert!(cs.iter().all(|c| c.audit.verify_chain().is_ok()));
        assert_eq!(peers.len(), n - 1);
    }
}
#[test]
fn fleet_s10_script_writes_the_conf_this_crate_reads() {
    let script = include_str!("../../../tools/fleet/swarmhud-fleet-s10.zsh");
    assert!(script.contains("print \"remote_admin=manage\"") && script.contains("print \"log_sharing=$LOGS\""));
    let conf = "# SwarmHUD S10 remote management (written by swarmhud-fleet-s10.zsh; removed by its undo)\nremote_admin=manage\nlog_sharing=true\n";
    assert_eq!(TargetPolicy::from_conf(conf), TargetPolicy { mode: RemoteAdminMode::Manage, log_sharing: true });
    assert!(!TargetPolicy::from_conf(&conf.replace("true", "false")).log_sharing);
}

#[test]
fn p15_node_accepts_its_own_signed_requests_but_not_unenrolled_sources() {
    let (mut net, _c) = swarm(3, true);
    // airhub commanding itself: the commander knows itself as a destination.
    let mut me = Commander::new("airhub", boot("airhub"), KEY, &["airhub", "alphapro", "airclient"]);
    for a in [Action::StopEngine, Action::StartEngine, Action::Logs { lines: 5 }] {
        let ph = a.phrase("airhub");
        let sc = me.issue("airhub", boot("airhub"), a.clone(), ph.as_deref(), T0, 30_000).unwrap();
        let r = net.t_mut("airhub").handle(&sc.bytes, Link::Thunderbolt, T0, None);
        assert!(matches!(a, Action::Logs { .. }) || r.status == 200, "self request {:?} refused: {} {}", a, r.status, r.decision);
        assert!(!r.decision.contains("unenrolled"), "{:?}", r);
    }
    // forged self-claim (wrong key) is still refused 401
    let mut evil = Commander::new("airhub", boot("airhub"), [9u8; 32], &["airhub"]);
    let ph = Action::StopEngine.phrase("airhub").unwrap();
    let sc = evil.issue("airhub", boot("airhub"), Action::StopEngine, Some(&ph), T0, 30_000).unwrap();
    assert_eq!(net.t_mut("airhub").handle(&sc.bytes, Link::Thunderbolt, T0, None).status, 401);
    // unenrolled source still refused 403
    let mut stranger = Commander::new("mediaserver", 2, KEY, &["airhub"]);
    let sc = stranger.issue("airhub", boot("airhub"), Action::StopEngine, Some(&ph), T0, 30_000).unwrap();
    let r = net.t_mut("airhub").handle(&sc.bytes, Link::Thunderbolt, T0, None);
    assert!(r.status == 403 && r.decision.contains("unenrolled"));
}

#[test]
fn p15_self_request_still_obeys_remote_admin_policy() {
    let (mut net, _c) = swarm(3, false);
    let mut me = Commander::new("airhub", boot("airhub"), KEY, &["airhub"]);
    let ph = Action::StopEngine.phrase("airhub").unwrap();
    let sc = me.issue("airhub", boot("airhub"), Action::StopEngine, Some(&ph), T0, 30_000).unwrap();
    let r = net.t_mut("airhub").handle(&sc.bytes, Link::Thunderbolt, T0, None);
    assert!(r.status == 403 && r.decision.contains("not opted in"), "{} {}", r.status, r.decision);
}
