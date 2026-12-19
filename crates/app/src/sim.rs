//! SIMULATION source for the swarm (link, slot CRC, health, transcript) until the network stages.
//! Every value here is a simulation parameter and the UI labels it SIM (row 0 legend,
//! RING-0 "NET SIM" tag, chat "TRANSCRIPT SIM" tag). Text formats come from llm.asm (proto::log).

use swarmhud_proto::{log, swarm_ip, Health, Kind};
use swarmhud_telemetry::Snapshot;
use swarmhud_transport::LinkKind;
use swarmhud_tui::{ChatLine, Tag};

use crate::NodeConfig;

/// Simulated slot CRC32 before and after the hot swap.
pub const SIM_CRC: (u32, u32) = (0xc88f_a686, 0x0fb6_e337);
/// Simulated self-test failures before the patch.
pub const SIM_FAILED_INPUTS: u32 = 2475;
/// Simulated slot generation after the patch.
pub const SIM_GEN: u32 = 2;
/// Simulated throughput bar after healing, %.
pub const SIM_THROUGHPUT_PCT: u32 = 44;

/// Swarm values for one node.
#[derive(Clone, Debug, PartialEq)]
pub struct SwarmState {
    /// Active link.
    pub link: Option<LinkKind>,
    /// Slot CRC32.
    pub crc: Option<u32>,
    /// Health.
    pub health: Option<Health>,
    /// Transcript.
    pub transcript: Vec<ChatLine>,
}

/// The swarm simulation (the S1 Node 01 repair story).
pub struct SwarmSim;

impl SwarmSim {
    /// State for this node. Chip and macOS version in the banner come from live telemetry.
    pub fn state(cfg: &NodeConfig, snap: &Snapshot, model_full: &str, ai: &str) -> SwarmState {
        let (old, new) = SIM_CRC;
        let ip = swarm_ip(cfg.node);
        let os = snap.os_version.as_deref().unwrap_or("--");
        let chip = snap.chip.as_deref().unwrap_or("unknown chip");
        let transcript = vec![
            ChatLine::new("Swarm> ", Tag::Accent, &format!("SwarmHUD node {:02} {}  /  {ip}", cfg.node, cfg.role().as_str().to_ascii_uppercase()), Tag::Accent),
            ChatLine::plain(&format!("macOS {os}  /  {model_full} (MLX)  /  {chip}"), Tag::Muted),
            ChatLine::new("Swarm> ", Tag::You, "roll call: Node 2 WITNESS, Node 3 OWNER  /  link TB", Tag::You),
            ChatLine::plain(&log::rx_hmac_ok(Kind::Sos, 3), Tag::Teal),
            ChatLine::new(&log::node_prefix(3), Tag::You, "tps_bar self-test failed, sending source and 5 vectors", Tag::Text),
            ChatLine::plain(log::FAULT_BANNER, Tag::Red),
            ChatLine::plain(&log::inputs_failed(SIM_FAILED_INPUTS), Tag::Red),
            ChatLine::new(ai, Tag::Ai, "x / 2500 truncates to 0 for every x below 2500, so the bar stays at 0% until full scale. Multiply before dividing.", Tag::Ink),
            ChatLine::new(ai, Tag::Ai, "PATCH: x * 100 / 2500", Tag::Ink),
            ChatLine::plain(log::PATCHING_BANNER, Tag::Amber),
            ChatLine::plain(&log::rx_hmac_ok(Kind::Result, 3), Tag::Teal),
            ChatLine::plain(&log::forward_pass(swarmhud_proto::SELFTEST_INPUTS), Tag::Lime),
            ChatLine::plain(&log::reverse_pass(swarmhud_proto::SELFTEST_INPUTS), Tag::Lime),
            ChatLine::plain(log::BANK_SWAP, Tag::Lime),
            ChatLine::plain(&log::crc_change(old, new), Tag::Lime),
            ChatLine::plain(log::HEALED_BANNER, Tag::You),
            ChatLine::plain(log::VERIFIED, Tag::Teal),
            ChatLine::plain(&log::verified_detail(3, SIM_GEN, new), Tag::Teal),
            ChatLine::plain(&log::throughput_bar(SIM_THROUGHPUT_PCT), Tag::Muted),
            ChatLine::new("You> ", Tag::Amber, "status of the swarm?", Tag::Text),
            ChatLine::new(ai, Tag::Ai, &format!("All three nodes are HEALTHY. Node 3 runs bank B (gen {SIM_GEN}, CRC32 {}), verified by Node 2.", swarmhud_proto::crc_text(new)), Tag::Ink),
        ];
        SwarmState { link: Some(LinkKind::Thunderbolt), crc: Some(new), health: Some(Health::Healthy), transcript }
    }
}
