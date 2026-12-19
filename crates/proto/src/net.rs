//! Ethernet II / IPv4 / UDP / TCP framing for the one SWM1 link, as the upstream tests build it.
//!
//! Upstream (alesha-pro/llm.asm, alesha-pro/baremetal-swarm, commit 70add6f8, under 00-engine/baremetal/): tests/swarm_ci.py frame() and checksum() (beacon frames, 122 bytes), tests/test_swarm_http.py
//! frame() (TCP segments) and tests/live3term/wire.py (4-byte big-endian length prefix, 14..=1522-byte frames
//! on the switch socket). SwarmHUD carries one HTTP message per TCP segment (no handshake or retransmission:
//! the local link is lossless); the headers and checksums are the upstream ones.

use crate::beacon::{node_ip, node_mac, BEACON_LEN};
use crate::BEACON_PORT;
use std::fmt;

/// Broadcast MAC.
pub const BROADCAST: [u8; 6] = [0xff; 6];
/// EtherType IPv4.
pub const ETHERTYPE_IPV4: u16 = 0x0800;
/// Smallest frame on the link (Ethernet header).
pub const MIN_FRAME: usize = 14;
/// Largest frame on the link (wire.py: 14 <= size <= 1522).
pub const MAX_FRAME: usize = 1522;
/// A beacon frame: 14 Ethernet + 20 IPv4 + 8 UDP + 80 beacon.
pub const BEACON_FRAME_LEN: usize = 122;
/// TCP window used by the upstream test frames.
pub const TCP_WINDOW: u16 = 2048;
/// TCP flag bits.
pub mod tcp_flags {
    /// FIN.
    pub const FIN: u8 = 0x01;
    /// SYN.
    pub const SYN: u8 = 0x02;
    /// RST.
    pub const RST: u8 = 0x04;
    /// PSH.
    pub const PSH: u8 = 0x08;
    /// ACK.
    pub const ACK: u8 = 0x10;
}

/// Why a frame is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// Wrong or too short length.
    Length(usize),
    /// Not the expected Ethernet/IP/UDP/TCP shape.
    Shape(&'static str),
    /// IPv4 header checksum wrong.
    IpChecksum,
    /// UDP or TCP checksum wrong (or zero for UDP).
    L4Checksum,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for FrameError {}

/// Internet checksum (one's complement of the one's-complement sum of 16-bit words), as swarm_ci.py checksum().
/// An odd trailing byte is padded with zero.
pub fn checksum(data: &[u8]) -> u16 {
    let mut x: u32 = 0;
    for c in data.chunks(2) {
        x += u32::from(u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]));
    }
    while x > 0xffff { x = (x >> 16) + (x & 0xffff); }
    0xffff - x as u16
}

fn ipv4_header(total: usize, ident: u16, proto: u8, src: [u8; 4], dst: [u8; 4]) -> [u8; 20] {
    let mut h = [0u8; 20];
    h[0] = 0x45;
    h[2..4].copy_from_slice(&(total as u16).to_be_bytes());
    h[4..6].copy_from_slice(&ident.to_be_bytes());
    h[6..8].copy_from_slice(&0x4000u16.to_be_bytes());
    h[8] = 64;
    h[9] = proto;
    h[12..16].copy_from_slice(&src);
    h[16..20].copy_from_slice(&dst);
    let c = checksum(&h);
    h[10..12].copy_from_slice(&c.to_be_bytes());
    h
}

/// The 122-byte broadcast frame for a beacon from node, exactly as swarm_ci.py frame(n, msg, ident).
pub fn beacon_frame(node: u8, beacon: &[u8; BEACON_LEN], ident: u16) -> Vec<u8> {
    let src = node_ip(node);
    let dst = [255u8; 4];
    let ulen = (8 + BEACON_LEN) as u16;
    let mut udp = Vec::with_capacity(usize::from(ulen));
    udp.extend_from_slice(&BEACON_PORT.to_be_bytes());
    udp.extend_from_slice(&BEACON_PORT.to_be_bytes());
    udp.extend_from_slice(&ulen.to_be_bytes());
    udp.extend_from_slice(&[0, 0]);
    udp.extend_from_slice(beacon);
    let mut pseudo = Vec::with_capacity(12 + udp.len());
    pseudo.extend_from_slice(&src);
    pseudo.extend_from_slice(&dst);
    pseudo.extend_from_slice(&[0, 17]);
    pseudo.extend_from_slice(&ulen.to_be_bytes());
    pseudo.extend_from_slice(&udp);
    let ck = match checksum(&pseudo) { 0 => 0xffff, c => c };
    udp[6..8].copy_from_slice(&ck.to_be_bytes());
    let mut f = Vec::with_capacity(BEACON_FRAME_LEN);
    f.extend_from_slice(&BROADCAST);
    f.extend_from_slice(&node_mac(node));
    f.extend_from_slice(&ETHERTYPE_IPV4.to_be_bytes());
    f.extend_from_slice(&ipv4_header(20 + udp.len(), ident, 17, src, dst));
    f.extend_from_slice(&udp);
    f
}

/// A beacon frame's sender addresses and payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BeaconFrame<'a> {
    /// Ethernet source MAC.
    pub src_mac: [u8; 6],
    /// IPv4 source address.
    pub src_ip: [u8; 4],
    /// The 80-byte beacon.
    pub payload: &'a [u8],
}

/// Accept a beacon frame only in the exact shape beacon.inc sw_udp checks: 122 bytes, broadcast destination,
/// IPv4 with IHL 5 and TTL 64, UDP to 255.255.255.255, ports 41435 -> 41435, UDP length 88, valid IP checksum,
/// non-zero valid UDP checksum.
pub fn parse_beacon_frame(f: &[u8]) -> Result<BeaconFrame<'_>, FrameError> {
    if f.len() != BEACON_FRAME_LEN { return Err(FrameError::Length(f.len())); }
    if f[0..6] != BROADCAST { return Err(FrameError::Shape("destination is not broadcast")); }
    if f[12..14] != ETHERTYPE_IPV4.to_be_bytes() { return Err(FrameError::Shape("not IPv4")); }
    let ip = &f[14..34];
    if ip[0] != 0x45 || ip[8] != 64 || ip[9] != 17 { return Err(FrameError::Shape("IPv4 version, TTL or protocol")); }
    if u16::from_be_bytes([ip[2], ip[3]]) != 108 { return Err(FrameError::Shape("IPv4 total length")); }
    if ip[16..20] != [255; 4] { return Err(FrameError::Shape("destination is not 255.255.255.255")); }
    if checksum(ip) != 0 { return Err(FrameError::IpChecksum); }
    let udp = &f[34..];
    let port = BEACON_PORT.to_be_bytes();
    if udp[0..2] != port || udp[2..4] != port { return Err(FrameError::Shape("UDP ports")); }
    if u16::from_be_bytes([udp[4], udp[5]]) != 88 { return Err(FrameError::Shape("UDP length")); }
    if udp[6..8] == [0, 0] { return Err(FrameError::L4Checksum); }
    let mut pseudo = Vec::with_capacity(12 + udp.len());
    pseudo.extend_from_slice(&ip[12..20]);
    pseudo.extend_from_slice(&[0, 17, 0, 88]);
    pseudo.extend_from_slice(udp);
    if checksum(&pseudo) != 0 { return Err(FrameError::L4Checksum); }
    let mut src_mac = [0u8; 6];
    src_mac.copy_from_slice(&f[6..12]);
    let mut src_ip = [0u8; 4];
    src_ip.copy_from_slice(&ip[12..16]);
    Ok(BeaconFrame { src_mac, src_ip, payload: &udp[8..] })
}

/// One TCP segment between swarm nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TcpSegment<'a> {
    /// Source node id.
    pub src: u8,
    /// Destination node id.
    pub dst: u8,
    /// Source port.
    pub sport: u16,
    /// Destination port.
    pub dport: u16,
    /// Sequence number.
    pub seq: u32,
    /// Acknowledgement number.
    pub ack: u32,
    /// Flag bits.
    pub flags: u8,
    /// Payload.
    pub payload: &'a [u8],
}

/// Build a node-to-node TCP frame exactly as test_swarm_http.py frame(): IPv4 id 1, DF, TTL 64, 20-byte TCP
/// header (data offset 5), window 2048, padded to 60 bytes.
pub fn tcp_frame(seg: &TcpSegment<'_>) -> Vec<u8> {
    let (src, dst) = (node_ip(seg.src), node_ip(seg.dst));
    let mut tcp = Vec::with_capacity(20 + seg.payload.len());
    tcp.extend_from_slice(&seg.sport.to_be_bytes());
    tcp.extend_from_slice(&seg.dport.to_be_bytes());
    tcp.extend_from_slice(&seg.seq.to_be_bytes());
    tcp.extend_from_slice(&seg.ack.to_be_bytes());
    tcp.push(0x50);
    tcp.push(seg.flags);
    tcp.extend_from_slice(&TCP_WINDOW.to_be_bytes());
    tcp.extend_from_slice(&[0, 0, 0, 0]);
    tcp.extend_from_slice(seg.payload);
    let cs = checksum(&tcp_pseudo(src, dst, &tcp));
    tcp[16..18].copy_from_slice(&cs.to_be_bytes());
    let mut f = Vec::with_capacity(34 + tcp.len());
    f.extend_from_slice(&node_mac(seg.dst));
    f.extend_from_slice(&node_mac(seg.src));
    f.extend_from_slice(&ETHERTYPE_IPV4.to_be_bytes());
    f.extend_from_slice(&ipv4_header(20 + tcp.len(), 1, 6, src, dst));
    f.extend_from_slice(&tcp);
    if f.len() < 60 { f.resize(60, 0); }
    f
}

fn tcp_pseudo(src: [u8; 4], dst: [u8; 4], tcp: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(12 + tcp.len());
    p.extend_from_slice(&src);
    p.extend_from_slice(&dst);
    p.extend_from_slice(&6u16.to_be_bytes());
    p.extend_from_slice(&(tcp.len() as u16).to_be_bytes());
    p.extend_from_slice(tcp);
    p
}

fn node_of_ip(ip: &[u8]) -> Option<u8> {
    match ip { [10, 77, 0, n] if (11..=13).contains(n) => Some(n - 10), _ => None }
}

/// Parse a node-to-node TCP frame: unicast MACs and IPs of nodes 1..=3 that agree with each other, IPv4 IHL 5,
/// TTL 64, valid IP and TCP checksums, data offset 5 (wire.py checks).
pub fn parse_tcp_frame(f: &[u8]) -> Result<TcpSegment<'_>, FrameError> {
    if f.len() < 54 || f.len() > MAX_FRAME { return Err(FrameError::Length(f.len())); }
    if f[12..14] != ETHERTYPE_IPV4.to_be_bytes() { return Err(FrameError::Shape("not IPv4")); }
    let ip = &f[14..34];
    if ip[0] != 0x45 || ip[8] != 64 || ip[9] != 6 { return Err(FrameError::Shape("IPv4 version, TTL or protocol")); }
    let total = usize::from(u16::from_be_bytes([ip[2], ip[3]]));
    if total < 40 || 14 + total > f.len() { return Err(FrameError::Length(f.len())); }
    if checksum(ip) != 0 { return Err(FrameError::IpChecksum); }
    let (src, dst) = match (node_of_ip(&ip[12..16]), node_of_ip(&ip[16..20])) {
        (Some(s), Some(d)) if s != d => (s, d),
        _ => return Err(FrameError::Shape("addresses are not two swarm nodes")),
    };
    if f[0..6] != node_mac(dst) || f[6..12] != node_mac(src) { return Err(FrameError::Shape("MAC does not match IP")); }
    let tcp = &f[34..14 + total];
    if tcp[12] != 0x50 { return Err(FrameError::Shape("TCP data offset")); }
    let mut s4 = [0u8; 4];
    s4.copy_from_slice(&ip[12..16]);
    let mut d4 = [0u8; 4];
    d4.copy_from_slice(&ip[16..20]);
    if checksum(&tcp_pseudo(s4, d4, tcp)) != 0 { return Err(FrameError::L4Checksum); }
    let be32 = |i: usize| u32::from_be_bytes([tcp[i], tcp[i + 1], tcp[i + 2], tcp[i + 3]]);
    Ok(TcpSegment {
        src, dst,
        sport: u16::from_be_bytes([tcp[0], tcp[1]]),
        dport: u16::from_be_bytes([tcp[2], tcp[3]]),
        seq: be32(4), ack: be32(8), flags: tcp[13], payload: &tcp[20..],
    })
}
