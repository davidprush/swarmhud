//! S9: 1..N nodes, user-chosen roles, off-host Doctor/Witness quorum, Local mode.
use swarmhud_heal::cluster::*;
use S9Role::*;

fn rs(s: &str) -> RoleSet { RoleSet::parse(s).unwrap() }
fn host(i: usize) -> String { format!("mac{i:02}") }
fn id(i: usize) -> u32 { node_id_for_host(&host(i)) }

/// Registry seen from node 0 with every listed node reachable.
fn swarm(roles: &[&str]) -> Registry {
    let peers: Vec<String> = (1..roles.len()).map(host).collect();
    let pr: Vec<&str> = peers.iter().map(|s| s.as_str()).collect();
    let mut r = Registry::new(NodeConfig::new(&host(0), rs(roles[0]), &pr)).unwrap();
    for (i, x) in roles.iter().enumerate().skip(1) { r.observe(&host(i), rs(x)).unwrap(); }
    r
}

/// Full heal for one owner: fault, every eligible Doctor offers a verified patch, every Witness votes AGREE.
fn heal(reg: &Registry, hc: &mut HealCoordinator, owner: u32) -> RoundState {
    let st = hc.fault(reg, owner, 1);
    if st != RoundState::AwaitPatch { return st; }
    let ds = reg.off_host(owner, Doctor);
    assert_eq!(hc.patch(reg, owner, 1, ds[0], true), PatchOutcome::Accepted);
    for d in &ds[1..] { assert_eq!(hc.patch(reg, owner, 1, *d, true), PatchOutcome::IgnoredDuplicate); }
    let mut last = RoundState::AwaitVotes;
    for w in reg.off_host(owner, Witness) { last = hc.vote(reg, owner, w, true); }
    last
}

#[test]
fn roles_parse_any_subset_and_reject_bad() {
    assert_eq!(rs("Owner,Doctor,Witness").bits(), 7);
    assert_eq!(rs(" witness , owner ").to_string(), "Owner,Witness");
    assert_eq!(rs("Owner").to_string(), "Owner");
    assert!(matches!(RoleSet::parse(""), Err(ConfigError::BadRole(_))));
    assert!(matches!(RoleSet::parse("Owner,Owner"), Err(ConfigError::BadRole(_))));
    assert!(matches!(RoleSet::parse("Nurse"), Err(ConfigError::BadRole(_))));
    assert_eq!(RoleSet::all().len(), 7);
}

#[test]
fn config_parses_roles_peers_and_ignores_legacy_mapping() {
    let c = NodeConfig::parse("# S8\nmac=AirClient\nnode=3\nrole=owner\nroles=Doctor,Witness\npeers=AlphaPro, AirHub.local\n").unwrap();
    assert_eq!(c.host, "airclient");
    assert_eq!(c.roles.to_string(), "Doctor,Witness", "roles= wins; legacy role=owner ignored");
    assert_eq!(c.node_id, node_id_for_host("AirClient"));
    assert_ne!(c.node_id, 3, "no hard-wired id");
    assert_eq!(c.peers, vec!["alphapro".to_string(), "airhub".to_string()]);
    assert_eq!(NodeConfig::parse("mac=x\n"), Err(ConfigError::NoRoles));
    assert_eq!(NodeConfig::parse("roles=Owner\n"), Err(ConfigError::NoHost));
}

#[test]
fn node_ids_stable_host_keyed_and_collision_free() {
    assert_eq!(node_id_for_host("AlphaPro"), node_id_for_host(" alphapro.local. "));
    let mut seen = std::collections::BTreeSet::new();
    for i in 0..4096 { assert!(seen.insert(node_id_for_host(&format!("host-{i}"))), "collision at {i}"); }
    for h in ["AlphaPro", "AirHub", "AirClient", "BotMachine", "MediaServer"] { assert!(seen.insert(node_id_for_host(h))); }
    let a = swarm(&["Owner", "Doctor", "Witness"]);
    let b = swarm(&["Owner", "Doctor", "Witness", "Witness", "Doctor", "Owner"]);
    assert_eq!(a.me().node_id, b.me().node_id, "id does not depend on swarm size");
}

#[test]
fn one_node_is_local_self_heal_unavailable() {
    let reg = Registry::new(NodeConfig::new("BotMachine", rs("Owner,Doctor,Witness"), &[])).unwrap();
    assert_eq!(reg.mode(), Mode::Local);
    assert_eq!(hud_self_heal(&reg), HudSelfHeal::LocalUnavailable);
    let mut hc = HealCoordinator::new();
    assert_eq!(hc.fault(&reg, reg.me().node_id, 1), RoundState::Unavailable);
    assert_eq!(hc.slot(reg.me().node_id), SlotView { bank: 'A', gen: 1 });
    let s = status_json(&reg, &hc);
    assert!(s.contains(r#""mode": "local""#) && s.contains(r#""self_heal": "unavailable""#), "{s}");
}

#[test]
fn two_nodes_heal_with_doctor_witness_on_other_mac() {
    let reg = swarm(&["Owner", "Doctor,Witness"]);
    let mut hc = HealCoordinator::new();
    assert_eq!(heal(&reg, &mut hc, id(0)), RoundState::Committed);
    assert_eq!(hc.slot(id(0)), SlotView { bank: 'B', gen: 2 });
    assert!(status_json(&reg, &hc).contains(r#""mode": "swarm""#));
}

#[test]
fn two_nodes_both_full_roles_heal_each_other_independently() {
    let reg = swarm(&["Owner,Doctor,Witness", "Owner,Doctor,Witness"]);
    let mut hc = HealCoordinator::new();
    assert_eq!(heal(&reg, &mut hc, id(0)), RoundState::Committed);
    assert_eq!(heal(&reg, &mut hc, id(1)), RoundState::Committed);
    // own roles never count: each Owner was healed only by the other Mac
    assert_eq!(hc.round(id(0)).unwrap().patch_from, Some(id(1)));
    assert_eq!(hc.round(id(1)).unwrap().patch_from, Some(id(0)));
}

#[test]
fn three_nodes_s8_layout_via_roles_not_ids() {
    let reg = swarm(&["Owner", "Doctor", "Witness"]);
    let mut hc = HealCoordinator::new();
    assert_eq!(heal(&reg, &mut hc, id(0)), RoundState::Committed);
}

#[test]
fn four_nodes_two_witness_majority_needs_both() {
    let reg = swarm(&["Owner", "Doctor", "Witness", "Witness"]);
    let mut hc = HealCoordinator::new();
    hc.fault(&reg, id(0), 1);
    hc.patch(&reg, id(0), 1, id(1), true);
    assert_eq!(hc.vote(&reg, id(0), id(2), true), RoundState::AwaitVotes, "1 of 2 is not a majority");
    assert_eq!(hc.vote(&reg, id(0), id(3), true), RoundState::Committed);
}

#[test]
fn six_nodes_multi_owner_multi_doctor_multi_witness() {
    let reg = swarm(&["Owner", "Owner", "Doctor", "Doctor", "Witness", "Witness,Doctor"]);
    assert_eq!(reg.owners().len(), 2);
    let mut hc = HealCoordinator::new();
    assert_eq!(heal(&reg, &mut hc, id(0)), RoundState::Committed);
    assert_eq!(hc.slot(id(1)), SlotView { bank: 'A', gen: 1 }, "other Owner untouched");
    assert_eq!(heal(&reg, &mut hc, id(1)), RoundState::Committed);
}

#[test]
fn every_role_combination_for_three_nodes() {
    let all = RoleSet::all();
    let (mut healed, mut held, mut combos) = (0, 0, 0);
    for a in &all { for b in &all { for c in &all {
        combos += 1;
        let set = [*a, *b, *c];
        let names: Vec<String> = set.iter().map(|r| r.to_string()).collect();
        let nr: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let reg = swarm(&nr);
        let mut hc = HealCoordinator::new();
        for (i, r) in set.iter().enumerate() {
            if !r.has(Owner) { continue; }
            let others: Vec<&RoleSet> = set.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, x)| x).collect();
            let mut want_missing = vec![];
            if !others.iter().any(|x| x.has(Doctor)) { want_missing.push(Doctor); }
            if !others.iter().any(|x| x.has(Witness)) { want_missing.push(Witness); }
            assert_eq!(reg.missing_roles(id(i)), want_missing, "{nr:?} owner {i}");
            let st = heal(&reg, &mut hc, id(i));
            if want_missing.is_empty() { assert_eq!(st, RoundState::Committed, "{nr:?} owner {i}"); healed += 1; }
            else {
                assert_eq!(st, RoundState::Held(want_missing.clone()), "{nr:?} owner {i}");
                assert_eq!(hc.slot(id(i)), SlotView { bank: 'A', gen: 1 }, "slot unchanged");
                held += 1;
            }
        }
    }}}
    assert_eq!(combos, 343);
    assert!(healed > 0 && held > 0, "healed {healed} held {held}");
}

#[test]
fn mixed_multi_role_macs() {
    for (layout, owner_heals) in [
        (vec!["Owner", "Doctor,Witness"], vec![true]),
        (vec!["Owner,Doctor,Witness", "Owner,Doctor,Witness", "Owner,Doctor,Witness"], vec![true, true, true]),
        (vec!["Owner,Doctor", "Owner,Witness"], vec![false, false]),
        (vec!["Owner,Doctor", "Owner,Witness", "Doctor"], vec![true, false]),
    ] {
        let reg = swarm(&layout);
        let mut hc = HealCoordinator::new();
        let owners: Vec<usize> = (0..layout.len()).filter(|i| rs(layout[*i]).has(Owner)).collect();
        for (k, i) in owners.iter().enumerate() {
            let st = heal(&reg, &mut hc, id(*i));
            assert_eq!(st == RoundState::Committed, owner_heals[k], "{layout:?} owner {i}: {st:?}");
        }
    }
    // Owner+Doctor with Owner+Witness: each misses the role it holds itself
    let reg = swarm(&["Owner,Doctor", "Owner,Witness"]);
    assert_eq!(reg.missing_roles(id(0)), vec![Doctor]);
    assert_eq!(reg.missing_roles(id(1)), vec![Witness]);
}

#[test]
fn missing_role_cases_keep_slot_and_name_roles_in_status() {
    for (layout, want, json) in [
        (vec!["Owner", "Witness"], vec![Doctor], r#""missing_roles": ["Doctor"]"#),
        (vec!["Owner", "Doctor"], vec![Witness], r#""missing_roles": ["Witness"]"#),
        (vec!["Owner", "Owner"], vec![Doctor, Witness], r#""missing_roles": ["Doctor", "Witness"]"#),
        (vec!["Owner,Doctor,Witness", "Owner"], vec![Doctor, Witness], r#""missing_roles": ["Doctor", "Witness"]"#),
    ] {
        let reg = swarm(&layout);
        let mut hc = HealCoordinator::new();
        assert_eq!(heal(&reg, &mut hc, id(0)), RoundState::Held(want.clone()), "{layout:?}");
        assert_eq!(hc.slot(id(0)), SlotView { bank: 'A', gen: 1 });
        assert_eq!(hud_self_heal(&reg), HudSelfHeal::Missing(want));
        let s = status_json(&reg, &hc);
        assert!(s.contains(json) && s.contains(r#""self_heal": "held""#), "{s}");
        // no patch is accepted while held
        assert_eq!(hc.patch(&reg, id(0), 1, id(1), true), PatchOutcome::NoRound);
    }
}

#[test]
fn dark_doctor_counts_as_missing() {
    let mut reg = swarm(&["Owner", "Doctor", "Witness"]);
    reg.dark(&host(1));
    assert_eq!(reg.missing_roles(id(0)), vec![Doctor]);
    // configured-but-never-seen peers contribute no roles
    let r2 = Registry::new(NodeConfig::new("a", rs("Owner"), &["b", "c"])).unwrap();
    assert_eq!(r2.mode(), Mode::Swarm);
    assert_eq!(r2.missing_roles(r2.me().node_id), vec![Doctor, Witness]);
}

fn vote_case(witnesses: usize, agree: usize, disagree: usize) -> RoundState {
    let mut layout = vec!["Owner", "Doctor"];
    layout.extend(std::iter::repeat_n("Witness", witnesses));
    let reg = swarm(&layout);
    let mut hc = HealCoordinator::new();
    hc.fault(&reg, id(0), 1);
    assert_eq!(hc.patch(&reg, id(0), 1, id(1), true), PatchOutcome::Accepted);
    let mut st = RoundState::AwaitVotes;
    for k in 0..agree { st = hc.vote(&reg, id(0), id(2 + k), true); }
    for k in 0..disagree { st = hc.vote(&reg, id(0), id(2 + agree + k), false); }
    if st != RoundState::Committed { assert_eq!(hc.slot(id(0)), SlotView { bank: 'A', gen: 1 }); }
    st
}

#[test]
fn witness_split_votes() {
    assert_eq!(vote_case(2, 1, 1), RoundState::RolledBack, "1/1 tie: no commit");
    assert_eq!(vote_case(4, 2, 2), RoundState::RolledBack, "2/2 tie: no commit");
    assert_eq!(vote_case(3, 1, 2), RoundState::RolledBack, "DISAGREE majority");
    assert_eq!(vote_case(3, 2, 1), RoundState::Committed, "AGREE majority");
    assert_eq!(vote_case(1, 0, 1), RoundState::RolledBack);
    assert_eq!(vote_case(1, 1, 0), RoundState::Committed);
}

#[test]
fn votes_from_owner_self_or_non_witness_ignored() {
    let reg = swarm(&["Owner,Witness", "Doctor", "Witness"]);
    let mut hc = HealCoordinator::new();
    hc.fault(&reg, id(0), 1);
    hc.patch(&reg, id(0), 1, id(1), true);
    assert_eq!(hc.vote(&reg, id(0), id(0), true), RoundState::AwaitVotes, "Owner's own Witness role never counts");
    assert_eq!(hc.vote(&reg, id(0), id(1), true), RoundState::AwaitVotes, "Doctor cannot vote");
    assert_eq!(hc.vote(&reg, id(0), id(2), true), RoundState::Committed);
}

#[test]
fn multi_doctor_first_verified_wins() {
    let reg = swarm(&["Owner", "Doctor", "Doctor", "Doctor", "Witness"]);
    let mut hc = HealCoordinator::new();
    hc.fault(&reg, id(0), 7);
    assert_eq!(hc.patch(&reg, id(0), 7, id(2), false), PatchOutcome::RejectedUnverified);
    assert_eq!(hc.patch(&reg, id(0), 7, id(3), true), PatchOutcome::Accepted);
    assert_eq!(hc.patch(&reg, id(0), 7, id(1), true), PatchOutcome::IgnoredDuplicate);
    assert_eq!(hc.patch(&reg, id(0), 7, id(4), true), PatchOutcome::IgnoredDuplicate);
    assert_eq!(hc.round(id(0)).unwrap().patch_from, Some(id(3)));
    assert_eq!(hc.patch(&reg, id(0), 8, id(1), true), PatchOutcome::NoRound, "other fault number");
    let reg2 = swarm(&["Owner,Doctor", "Doctor", "Witness"]);
    let mut hc2 = HealCoordinator::new();
    hc2.fault(&reg2, id(0), 1);
    assert_eq!(hc2.patch(&reg2, id(0), 1, id(0), true), PatchOutcome::RejectedNotEligible, "self Doctor never counts");
}

#[test]
fn multi_owner_rounds_are_isolated() {
    let reg = swarm(&["Owner", "Owner", "Owner", "Doctor", "Witness", "Witness", "Witness"]);
    let mut hc = HealCoordinator::new();
    for o in 0..3 { assert_eq!(hc.fault(&reg, id(o), 1), RoundState::AwaitPatch); }
    for o in 0..3 { assert_eq!(hc.patch(&reg, id(o), 1, id(3), true), PatchOutcome::Accepted); }
    for w in 4..7 { hc.vote(&reg, id(0), id(w), true); }
    for w in 4..7 { hc.vote(&reg, id(1), id(w), false); }
    hc.vote(&reg, id(2), id(4), true);
    assert_eq!(hc.round(id(0)).unwrap().state, RoundState::Committed);
    assert_eq!(hc.round(id(1)).unwrap().state, RoundState::RolledBack);
    assert_eq!(hc.round(id(2)).unwrap().state, RoundState::AwaitVotes);
    assert_eq!(hc.slot(id(0)).gen, 2);
    assert_eq!(hc.slot(id(1)).gen, 1);
}

#[test]
fn witness_leaves_mid_heal() {
    // 3 Witnesses, 1 AGREE in; one Witness that had not voted leaves: 1 of 2 still not a majority, then the next AGREE commits.
    let mut reg = swarm(&["Owner", "Doctor", "Witness", "Witness", "Witness"]);
    let mut hc = HealCoordinator::new();
    hc.fault(&reg, id(0), 1);
    hc.patch(&reg, id(0), 1, id(1), true);
    hc.vote(&reg, id(0), id(2), true);
    reg.leave(&host(4));
    hc.membership_changed(&reg);
    assert_eq!(hc.round(id(0)).unwrap().state, RoundState::AwaitVotes);
    assert_eq!(hc.vote(&reg, id(0), id(3), true), RoundState::Committed);
    // the only Witness leaves mid-heal: Owner held safe, slot unchanged, missing Witness
    let mut reg = swarm(&["Owner", "Doctor", "Witness"]);
    let mut hc = HealCoordinator::new();
    hc.fault(&reg, id(0), 1);
    hc.patch(&reg, id(0), 1, id(1), true);
    reg.leave(&host(2));
    hc.membership_changed(&reg);
    assert_eq!(hc.round(id(0)).unwrap().state, RoundState::Held(vec![Witness]));
    assert_eq!(hc.slot(id(0)), SlotView { bank: 'A', gen: 1 });
    // departed Witness's late vote is ignored
    assert_eq!(hc.vote(&reg, id(0), id(2), true), RoundState::Held(vec![Witness]));
}

#[test]
fn leaving_witness_vote_is_dropped_and_majority_recomputed() {
    // 2 Witnesses: one AGREEs then goes dark; remaining Witness alone decides.
    let mut reg = swarm(&["Owner", "Doctor", "Witness", "Witness"]);
    let mut hc = HealCoordinator::new();
    hc.fault(&reg, id(0), 1);
    hc.patch(&reg, id(0), 1, id(1), true);
    hc.vote(&reg, id(0), id(2), true);
    reg.dark(&host(2));
    hc.membership_changed(&reg);
    assert_eq!(hc.round(id(0)).unwrap().state, RoundState::AwaitVotes, "dark Witness's AGREE no longer counts");
    assert_eq!(hc.vote(&reg, id(0), id(3), false), RoundState::RolledBack);
}

#[test]
fn doctor_or_witness_joins_mid_heal() {
    let mut reg = swarm(&["Owner", "Witness"]);
    let mut hc = HealCoordinator::new();
    assert_eq!(hc.fault(&reg, id(0), 1), RoundState::Held(vec![Doctor]));
    reg.observe("newdoctor", rs("Doctor")).unwrap();
    hc.membership_changed(&reg);
    assert_eq!(hc.round(id(0)).unwrap().state, RoundState::AwaitPatch);
    assert_eq!(hc.patch(&reg, id(0), 1, node_id_for_host("newdoctor"), true), PatchOutcome::Accepted);
    // a second Witness joins while votes are open: majority now needs 2 of 2
    reg.observe("newwitness", rs("Witness")).unwrap();
    hc.membership_changed(&reg);
    assert_eq!(hc.vote(&reg, id(0), id(1), true), RoundState::AwaitVotes);
    assert_eq!(hc.vote(&reg, id(0), node_id_for_host("newwitness"), true), RoundState::Committed);
}

#[test]
fn doctor_leaves_mid_heal_holds_safe_then_rejoins() {
    let mut reg = swarm(&["Owner", "Doctor", "Witness"]);
    let mut hc = HealCoordinator::new();
    hc.fault(&reg, id(0), 1);
    reg.dark(&host(1));
    hc.membership_changed(&reg);
    assert_eq!(hc.round(id(0)).unwrap().state, RoundState::Held(vec![Doctor]));
    reg.observe(&host(1), rs("Doctor")).unwrap();
    hc.membership_changed(&reg);
    assert_eq!(hc.round(id(0)).unwrap().state, RoundState::AwaitPatch);
}

#[test]
fn status_json_shape_for_non_owner_and_owner_rows() {
    let reg = swarm(&["Doctor", "Owner", "Witness"]);
    let mut hc = HealCoordinator::new();
    heal(&reg, &mut hc, id(1));
    let s = status_json(&reg, &hc);
    assert!(s.contains(r#""self_heal": "not_owner""#), "{s}");
    assert!(s.contains(&format!(r#""id": "{:08x}", "state": "committed", "bank": "B", "gen": 2"#, id(1))), "{s}");
    assert!(s.contains(r#""roles": ["Doctor"]"#) && s.contains(r#""peers_reachable": 2"#), "{s}");
}

#[test]
fn node_id_matches_fleet_script_derivation() {
    // tools/fleet/swarmhud-fleet.zsh node_id9: first 8 hex of SHA-256("swarmhud-s9-node" NUL host)
    assert_eq!(format!("{:08x}", node_id_for_host("AirClient")), "a3c1c12a");
}
