//! SWM1 beacon: 64-byte body plus a 16-byte truncated HMAC-SHA256 tag, 80 bytes in total.
//!
//! Upstream: alesha-pro/llm.asm, branch alesha-pro/baremetal-swarm (commit 70add6f8), 00-engine/baremetal/swarm/beacon.inc
//! (sw_beacon, sw_tag, sw_udp) and tests/swarm_ci.py packet():
//! struct.pack('!4sBBBB16sQQ4s6sHHHII', b'SWM1', 1, class, node, health, run, boot, seq, ip, mac, 8080,
//! code, flags, slot_gen, slot_crc) + `HMAC(swarm_key, b'SWM1-B' + body)[:16]`. All integers are big-endian.

use crate::HTTP_PORT;
use std::fmt;

/// Whole beacon (UDP payload) length.
pub const BEACON_LEN: usize = 80;
/// Signed body length.
pub const BODY_LEN: usize = 64;
/// Truncated tag length.
pub const TAG_LEN: usize = 16;
/// Magic at offset 0.
pub const MAGIC: [u8; 4] = *b"SWM1";
/// Wire version at offset 4.
pub const VERSION: u8 = 1;
/// HMAC domain prefix (sw_tag).
pub const DOMAIN: [u8; 6] = *b"SWM1-B";
/// Flag bit: a slot generation and CRC follow (beacon.inc ".slot").
pub const FLAG_SLOT: u16 = 4;
/// Beacon class 1: normal.
pub const CLASS_NORMAL: u8 = 1;
/// Beacon class 2: fault (only node 3 with health 2 = FAULT, beacon.inc ".kind").
pub const CLASS_FAULT: u8 = 2;

/// Locally administered node MAC 02:53:57:00:00:NN (swarm_ci.py mac()).
pub fn node_mac(node: u8) -> [u8; 6] { [0x02, 0x53, 0x57, 0x00, 0x00, node] }
/// Node address 10.77.0.(10+N) (swarm_ci.py ip()).
pub fn node_ip(node: u8) -> [u8; 4] { [10, 77, 0, 10u8.wrapping_add(node)] }

/// Decoded beacon fields (offsets in comments).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Beacon {
    /// 5: class (1 normal, 2 fault).
    pub class: u8,
    /// 6: sender node id (1..=3).
    pub node: u8,
    /// 7: health index (proto::Health order, 0..=6).
    pub health: u8,
    /// 8..24: swarm run id.
    pub run: [u8; 16],
    /// 24..32: sender boot id (non-zero).
    pub boot: u64,
    /// 32..40: beacon sequence (starts at 1, strictly increasing).
    pub seq: u64,
    /// 40..44: sender IPv4 address.
    pub ip: [u8; 4],
    /// 44..50: sender MAC.
    pub mac: [u8; 6],
    /// 50..52: HTTP port (8080).
    pub port: u16,
    /// 52..54: fault code (101 for the tps_bar defect).
    pub code: u16,
    /// 54..56: flags (0..=15; bit 2 = slot present).
    pub flags: u16,
    /// 56..60: slot generation.
    pub slot_gen: u32,
    /// 60..64: slot CRC32.
    pub slot_crc: u32,
}

/// Why a beacon is refused before or after the tag check (beacon.inc sw_udp branches).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeaconError {
    /// Not exactly 80 bytes.
    Length(usize),
    /// Magic is not "SWM1".
    Magic,
    /// Version is not 1.
    Version,
    /// Node id outside 1..=3.
    Node,
    /// Class not allowed for this node/health.
    Class,
    /// Health index above 6.
    Health,
    /// Port is not 8080.
    Port,
    /// Reserved flag bits set.
    Flags,
    /// Slot fields inconsistent with the slot flag.
    Slot,
    /// MAC is not 02:53:57:00:00:node.
    Mac,
    /// IP is not 10.77.0.(10+node).
    Ip,
}

impl fmt::Display for BeaconError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for BeaconError {}

impl Beacon {
    /// The 64 signed bytes.
    pub fn body(&self) -> [u8; BODY_LEN] {
        let mut b = [0u8; BODY_LEN];
        b[0..4].copy_from_slice(&MAGIC);
        b[4] = VERSION;
        b[5] = self.class;
        b[6] = self.node;
        b[7] = self.health;
        b[8..24].copy_from_slice(&self.run);
        b[24..32].copy_from_slice(&self.boot.to_be_bytes());
        b[32..40].copy_from_slice(&self.seq.to_be_bytes());
        b[40..44].copy_from_slice(&self.ip);
        b[44..50].copy_from_slice(&self.mac);
        b[50..52].copy_from_slice(&self.port.to_be_bytes());
        b[52..54].copy_from_slice(&self.code.to_be_bytes());
        b[54..56].copy_from_slice(&self.flags.to_be_bytes());
        b[56..60].copy_from_slice(&self.slot_gen.to_be_bytes());
        b[60..64].copy_from_slice(&self.slot_crc.to_be_bytes());
        b
    }

    /// HMAC input: b"SWM1-B" + body (70 bytes, sw_tag).
    pub fn mac_input(body: &[u8; BODY_LEN]) -> [u8; 70] {
        let mut m = [0u8; 70];
        m[..6].copy_from_slice(&DOMAIN);
        m[6..].copy_from_slice(body);
        m
    }

    /// Body followed by the tag.
    pub fn with_tag(&self, tag: &[u8; TAG_LEN]) -> [u8; BEACON_LEN] {
        let mut out = [0u8; BEACON_LEN];
        out[..BODY_LEN].copy_from_slice(&self.body());
        out[BODY_LEN..].copy_from_slice(tag);
        out
    }

    /// Decode an 80-byte beacon into fields and tag. Checks length, magic and version only.
    pub fn decode(b: &[u8]) -> Result<(Beacon, [u8; TAG_LEN]), BeaconError> {
        if b.len() != BEACON_LEN { return Err(BeaconError::Length(b.len())); }
        if b[0..4] != MAGIC { return Err(BeaconError::Magic); }
        if b[4] != VERSION { return Err(BeaconError::Version); }
        let u16_at = |i: usize| u16::from_be_bytes([b[i], b[i + 1]]);
        let u32_at = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let u64_at = |i: usize| { let mut x = [0u8; 8]; x.copy_from_slice(&b[i..i + 8]); u64::from_be_bytes(x) };
        let mut run = [0u8; 16];
        run.copy_from_slice(&b[8..24]);
        let mut ip = [0u8; 4];
        ip.copy_from_slice(&b[40..44]);
        let mut mac = [0u8; 6];
        mac.copy_from_slice(&b[44..50]);
        let mut tag = [0u8; TAG_LEN];
        tag.copy_from_slice(&b[BODY_LEN..]);
        Ok((Beacon {
            class: b[5], node: b[6], health: b[7], run, boot: u64_at(24), seq: u64_at(32), ip, mac,
            port: u16_at(50), code: u16_at(52), flags: u16_at(54), slot_gen: u32_at(56), slot_crc: u32_at(60),
        }, tag))
    }

    /// Field rules from beacon.inc sw_udp that do not need receiver state: node 1..=3, class 1, or class 2 only
    /// from node 3 with health 2; health <= 6; port 8080; flags <= 15; slot flag only from node 3 with a non-zero
    /// generation, otherwise generation and CRC zero; MAC and IP derived from the node id.
    pub fn check_fields(&self) -> Result<(), BeaconError> {
        if !(1..=3).contains(&self.node) { return Err(BeaconError::Node); }
        match self.class {
            CLASS_NORMAL => {}
            CLASS_FAULT if self.node == 3 && self.health == 2 => {}
            _ => return Err(BeaconError::Class),
        }
        if self.health > 6 { return Err(BeaconError::Health); }
        if self.port != HTTP_PORT { return Err(BeaconError::Port); }
        if self.flags > 0x000f { return Err(BeaconError::Flags); }
        if self.flags & FLAG_SLOT != 0 {
            if self.node != 3 || self.slot_gen == 0 { return Err(BeaconError::Slot); }
        } else if self.slot_gen != 0 || self.slot_crc != 0 {
            return Err(BeaconError::Slot);
        }
        if self.mac != node_mac(self.node) { return Err(BeaconError::Mac); }
        if self.ip != node_ip(self.node) { return Err(BeaconError::Ip); }
        Ok(())
    }
}
