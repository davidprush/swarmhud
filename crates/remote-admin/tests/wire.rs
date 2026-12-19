//! S10 wire helpers used by the swarmhud fleet CLI and the live node.
use swarmhud_remote_admin::wire::{json_field_raw, json_field_str, signed_status_body, verified_status};

#[test]
fn signed_status_round_trip_and_tamper() {
    let key = [7u8; 32];
    let inner = r#"{"mode":"swarm","peers":2,"boot":"00000000000000ab","node":{"host":"airclient","roles":"Owner","fit":{"advisory_only":true,"models":[{"a":"b,c"}]},"audit_len":3}}"#;
    let body = signed_status_body(&key, inner);
    assert_eq!(verified_status(&body, &key).as_deref(), Some(inner));
    assert!(verified_status(&body, &[8u8; 32]).is_none());
    assert!(verified_status(&body.replace("Owner", "Doctor"), &key).is_none());
    assert!(verified_status("", &key).is_none());
}

#[test]
fn json_fields_for_the_fleet_cli() {
    let j = r#"{"boot":"00ab","node":{"host":"airclient","log_sharing":false,"fit":{"x":[1,{"y":"}"}]},"audit_len":3}}"#;
    assert_eq!(json_field_str(j, "boot").as_deref(), Some("00ab"));
    let node = json_field_raw(j, "node").unwrap();
    assert!(node.starts_with('{') && node.ends_with('}'));
    assert_eq!(json_field_raw(node, "log_sharing"), Some("false"));
    assert_eq!(json_field_raw(node, "fit"), Some(r#"{"x":[1,{"y":"}"}]}"#));
    assert_eq!(json_field_raw(node, "audit_len"), Some("3"));
    assert!(json_field_str(j, "missing").is_none());
}
