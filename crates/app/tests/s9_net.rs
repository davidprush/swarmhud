//! S9 (proposal, pending David's OK): NET-line state from /swarm/status and --s9-net values.
use swarmhud::{parse_s9_net, s9_net_from_status};
use swarmhud_tui::S9Net;

#[test]
fn status_bodies_map_to_net_line_state() {
    assert_eq!(s9_net_from_status(r#"{"stage": "S9", "mode": "local", "self_heal": "unavailable", "missing_roles": []}"#), Some(S9Net::Local));
    assert_eq!(s9_net_from_status(r#"{"mode": "swarm", "self_heal": "held", "missing_roles": ["Doctor"], "owners": []}"#), Some(S9Net::Hold("DOCTOR".into())));
    assert_eq!(s9_net_from_status(r#"{"mode": "swarm", "self_heal": "held", "missing_roles": ["Witness"]}"#), Some(S9Net::Hold("WITNESS".into())));
    assert_eq!(s9_net_from_status(r#"{"mode": "swarm", "self_heal": "held", "missing_roles": ["Doctor", "Witness"]}"#), Some(S9Net::Hold("DOCTOR OR WITNESS".into())));
    assert_eq!(s9_net_from_status(r#"{"mode": "swarm", "self_heal": "ready", "missing_roles": []}"#), None);
    assert_eq!(s9_net_from_status(r#"{"stage": "S7", "id": 2}"#), None, "S7/S8 bodies keep today's NET line");
    assert_eq!(s9_net_from_status(""), None);
}

#[test]
fn cli_values() {
    assert_eq!(parse_s9_net("local"), Some(S9Net::Local));
    assert_eq!(parse_s9_net("HOLD:Doctor+Witness"), Some(S9Net::Hold("DOCTOR OR WITNESS".into())));
    assert_eq!(parse_s9_net("hold:both"), Some(S9Net::Hold("DOCTOR OR WITNESS".into())));
    assert_eq!(parse_s9_net("hold:nurse"), None);
}

#[test]
fn rendered_net_line_only_changes_when_set() {
    use swarmhud::{buffer_text, golden_view, render_buffer};
    use swarmhud_tui::{GlyphSet, Theme};
    let fx = swarmhud::Fixture::parse(&std::fs::read_to_string(swarmhud::golden_fixture_path()).unwrap(), "golden");
    let base = golden_view(&fx, GlyphSet::Full);
    let t0 = buffer_text(&render_buffer(&base, &Theme::huddy(), 128, 40));
    assert!(t0.contains("NET: TB 10.77.0.11 LIVE CRC 0fb6e337 HEALTHY"));
    for (s, want) in [(S9Net::Local, "NET: LOCAL  SELF-HEAL UNAVAILABLE"), (S9Net::Hold("WITNESS".into()), "NET: TB 10.77.0.11 HOLD: NO WITNESS")] {
        let mut vm = base.clone();
        vm.s9_net = Some(s);
        let t = buffer_text(&render_buffer(&vm, &Theme::huddy(), 128, 40));
        assert!(t.contains(want), "{want}");
        let diff: Vec<_> = t0.lines().zip(t.lines()).filter(|(a, b)| a != b).collect();
        assert_eq!(diff.len(), 1, "only the NET line changes");
    }
}
