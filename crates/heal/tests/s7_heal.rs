//! S7 in-process end-to-end tests: three real SwarmNodes (signed SWM1, replay guards) behind S5 MultiLinkNodes on three
//! simulated links, the real S6 RepairSlot on the Owner and an independent sandbox on the Witness.
use std::collections::VecDeque;
use swarmhud_heal::agents::{Verification, PATCH_DUE_MS};
use swarmhud_heal::*;
use swarmhud_proto::net::{tcp_flags, tcp_frame, TcpSegment};
use swarmhud_proto::rpc::{Route, XSwarm};
use swarmhud_proto::{Kind, SwarmMsg, HTTP_PORT};
use swarmhud_repair::{load_repair_key, Bank};
use swarmhud_signing::keys::{provision, MemoryKeyStore};
use swarmhud_signing::{SwarmKeys, Swm1};
use swarmhud_transport::multilink::{rank, LinkPolicy, MultiLinkNode};
use swarmhud_transport::node::{NodeConfig, SwarmNode};
use swarmhud_transport::LinkKind;

const LINKS: [LinkKind; 3] = [LinkKind::Thunderbolt, LinkKind::Ethernet, LinkKind::WiFi];

struct Net {
    eps: Vec<Endpoint>,
    keys: SwarmKeys,
    boots: [u64; 3],
    now: u64,
    link_up: [bool; 3],
    blackhole: [bool; 3],
    dark: [bool; 3],
    wire: VecDeque<(usize, LinkKind, Vec<u8>)>,
    tap: Vec<(usize, LinkKind, Vec<u8>, u64)>,
}

fn key_of(keys: &SwarmKeys) -> [u8; 32] {
    // Isolated store only.
    let mut s = MemoryKeyStore::default();
    provision(&mut s, 7, keys).unwrap();
    load_repair_key(&s, 7).unwrap()
}

impl Net {
    fn new(mode: DoctorMode, faults: OwnerFaults, think: u64) -> Net {
        let keys = SwarmKeys::generate().unwrap();
        let key = key_of(&keys);
        let boots = [0x1111, 0x2222, 0x3333];
        let mut eps = Vec::new();
        for id in 1..=3u8 {
            let mut ml = MultiLinkNode::new(SwarmNode::new(NodeConfig { id, mask: 7, boot: boots[usize::from(id - 1)], fault: id == 3 }, keys.clone()), LinkPolicy::default());
            for k in LINKS { let _ = ml.carrier(k, true, 0); }
            let agent: Box<dyn Agent> = match id {
                DOCTOR => Box::new(Doctor::new(key, mode, think)),
                WITNESS => Box::new(Witness::new(key, 0).unwrap()),
                _ => Box::new(Owner::new(key, faults, 400).unwrap()),
            };
            eps.push(Endpoint::new(ml, agent));
        }
        Net { eps, keys, boots, now: 0, link_up: [true; 3], blackhole: [false; 3], dark: [false; 3], wire: VecDeque::new(), tap: Vec::new() }
    }
    fn owner(&self) -> &Owner { self.eps[2].agent.as_any().downcast_ref().unwrap() }
    fn doctor(&self) -> &Doctor { self.eps[0].agent.as_any().downcast_ref().unwrap() }
    fn witness(&self) -> &Witness { self.eps[1].agent.as_any().downcast_ref().unwrap() }
    fn verification(&self) -> Verification { self.witness().record.clone() }
    fn push(&mut self, from: usize, outs: Vec<(LinkKind, Vec<u8>)>) {
        if self.dark[from] { return; }
        for (k, f) in outs { self.tap.push((from, k, f.clone(), self.now)); self.wire.push_back((from, k, f)); }
    }
    fn deliver(&mut self) {
        while let Some((from, k, f)) = self.wire.pop_front() {
            let i = rank(k);
            if !self.link_up[i] || self.blackhole[i] || self.dark[from] { continue; }
            for to in 0..3 {
                if to == from || self.dark[to] { continue; }
                let o = self.eps[to].ml.on_frame(k, &f, self.now);
                self.push(to, o);
            }
        }
    }
    fn set_link(&mut self, k: LinkKind, up: bool) {
        self.link_up[rank(k)] = up;
        for n in 0..3 { if !self.dark[n] { let o = self.eps[n].ml.carrier(k, up, self.now); self.push(n, o); } }
    }
    fn set_dark(&mut self, n: usize, dark: bool) {
        if dark { for k in LINKS { let _ = self.eps[n].ml.carrier(k, false, self.now); } self.dark[n] = true; }
        else { self.dark[n] = false; for k in LINKS { if self.link_up[rank(k)] { let o = self.eps[n].ml.carrier(k, true, self.now); self.push(n, o); } } }
    }
    fn step(&mut self) {
        self.now += 2;
        for n in 0..3 {
            if self.dark[n] { continue; }
            if self.now.is_multiple_of(50) { let o = self.eps[n].ml.beacon(); self.push(n, o); }
            if self.now.is_multiple_of(10) { let o = self.eps[n].ml.tick(self.now); self.push(n, o); }
            let o = self.eps[n].step(self.now);
            self.push(n, o);
        }
        self.deliver();
    }
    fn run_until(&mut self, limit: u64, done: impl Fn(&Net) -> bool) -> bool {
        while self.now < limit { self.step(); if done(self) { return true; } }
        false
    }
    fn healed(&self) -> bool { self.owner().state == OwnerState::Healed && self.doctor().result.as_deref() == Some("HEALED") }
    fn log(&self, n: usize) -> String { self.eps[n].log.join("\n") }
    fn events(&self, n: usize) -> String { self.eps[n].ml.node.events.join("\n") }
}

#[test]
fn canonical_incident_heals_end_to_end() {
    let mut net = Net::new(DoctorMode::Good, OwnerFaults::default(), 50);
    assert!(net.run_until(20_000, Net::healed), "owner:\n{}\ndoctor:\n{}", net.log(2), net.log(0));
    let o = net.owner();
    let st = o.slot.status();
    assert_eq!((st.active, st.generation, st.crc32), (Bank::B, 2, Some(0xaddd_3577)));
    let s = o.selftest.unwrap();
    assert_eq!((s.total - s.forward_pass, s.total - s.reverse_pass), (2475, 2475));
    assert_eq!((o.installs, o.refusals, o.rollbacks), (1, 0, 0));
    let v = net.verification();
    assert_eq!((v.state, v.gen, v.crc, v.forward, v.reverse), ("VERIFIED", 2, 0xaddd_3577, 2501, 2501));
    let sos = net.log(2);
    assert!(sos.contains("SOS queued"), "{sos}");
    assert!(net.log(0).contains("SOS verified from=3 fail=2475/2501") && net.log(0).contains("vectors=5"));
    // the SOS text carries the source snippet and 5 failing vectors
    let sos_tx = net.eps[2].ml.node.events.iter().any(|e| e.contains("SEND dst=1 kind=sos"));
    assert!(sos_tx);
    let json = net.witness().status_json(net.now, 2).unwrap();
    assert!(json.starts_with(r#"{"v":1,"id":2,"role":"witness","health":"HEALTHY","fault_code":0,"model_ready":false,"sim":true,"profile":"CPU_SIM""#), "{json}");
    assert!(json.contains(r#""verify":{"state":"VERIFIED","owner":3,"slot":"tps_bar","bank":"B","gen":2,"crc32":"addd3577""#), "{json}");
    assert!(json.ends_with("}}"));
}

#[test]
fn f1_bad_patch_is_refused_slot_unchanged_then_corrected() {
    let mut net = Net::new(DoctorMode::BadFirst, OwnerFaults::default(), 50);
    assert!(net.run_until(20_000, |n| n.owner().refusals == 1));
    let st = net.owner().slot.status();
    assert_eq!((st.active, st.generation, st.bank_b), (Bank::A, 1, None), "refused patch left the slot unchanged");
    assert!(net.log(2).contains("REFUSE patch reason=TestFailed-2475/2501 bank=A gen=1"), "{}", net.log(2));
    assert!(net.log(2).contains("unchanged=true"));
    assert!(net.run_until(20_000, Net::healed));
    assert_eq!(net.owner().slot.status().generation, 2);
    assert_eq!((net.owner().installs, net.owner().refusals), (1, 1));
}

#[test]
fn f2a_forged_patch_signature_is_refused() {
    let mut net = Net::new(DoctorMode::ForgeFirst, OwnerFaults::default(), 50);
    assert!(net.run_until(20_000, |n| n.owner().refusals == 1));
    assert!(net.log(2).contains("REFUSE patch reason=BadMac bank=A gen=1"), "{}", net.log(2));
    assert_eq!(net.owner().slot.status().generation, 1);
    assert!(net.run_until(20_000, Net::healed));
}

fn forged_frame(net: &Net, from: u8, to: u8, kind: Kind, text: &str) -> Vec<u8> {
    let mut wrong = net.keys.clone();
    wrong.pairs = [[0xee; 32]; 3];
    let x = XSwarm { src: from, dst: to, src_boot: net.boots[usize::from(from - 1)], dst_boot: net.boots[usize::from(to - 1)], counter: 1000 };
    let msg = SwarmMsg { from, to, id: 900, reply_to: 0, incident: 1, kind, hops: 0, text: text.as_bytes().to_vec() };
    let (q, _) = Swm1::new(from, x.src_boot, wrong).sign_request(Route::Msg, x, msg.to_json().into_bytes()).unwrap();
    tcp_frame(&TcpSegment { src: from, dst: to, sport: 49152 + u16::from(from) * 16 + u16::from(to), dport: HTTP_PORT, seq: 1000, ack: 0,
        flags: tcp_flags::PSH | tcp_flags::ACK | tcp_flags::FIN, payload: &q.to_wire(0) })
}

#[test]
fn f2b_forged_sos_and_forged_patch_envelopes_are_refused() {
    let mut net = Net::new(DoctorMode::Good, OwnerFaults::default(), 50);
    net.run_until(300, |_| false);
    // forged SOS (bad HMAC) to the Doctor before the real one
    let f = forged_frame(&net, 3, 1, Kind::Sos, "SOS tps_bar fail=2475/2501 bank=A gen=1 crc=00000000 src=x vec=25:1:0");
    let now = net.now;
    let o = net.eps[0].ml.on_frame(LinkKind::Thunderbolt, &f, now);
    net.push(0, o);
    assert!(net.events(0).contains("REJECT rpc src=3 code=401 reason=BadMac"));
    assert_eq!(net.doctor().sos_seen, 0);
    net.run_until(20_000, |n| n.owner().state == OwnerState::AwaitPatch);
    // forged PATCH (bad HMAC) to the Owner while it waits
    let patch = swarmhud_heal::wire::chunks("PATCH", &swarmhud_repair::SignedModule::sign(&[1; 32], swarmhud_repair::fixtures::CANONICAL_WASM.to_vec()));
    let f = forged_frame(&net, 1, 3, Kind::Note, &patch[0]);
    let now = net.now;
    let o = net.eps[2].ml.on_frame(LinkKind::Thunderbolt, &f, now);
    net.push(2, o);
    assert!(net.events(2).contains("REJECT rpc src=1 code=401 reason=BadMac"));
    assert_eq!((net.owner().installs, net.owner().refusals), (0, 0));
    assert!(net.run_until(20_000, Net::healed));
    assert_eq!((net.doctor().sos_seen, net.doctor().patches, net.owner().installs), (1, 1, 1));
}

#[test]
fn f3_replayed_sos_and_patch_are_refused() {
    // BadFirst: the Doctor sends two patches, so the first one is an older (stale) request on its lane.
    let mut net = Net::new(DoctorMode::BadFirst, OwnerFaults::default(), 50);
    assert!(net.run_until(20_000, Net::healed));
    let find = |net: &Net, from: usize, needle: &str| net.tap.iter().find(|(f, _, fr, _)| *f == from && fr.windows(needle.len()).any(|w| w == needle.as_bytes())).map(|t| t.2.clone()).unwrap();
    let sos = find(&net, 2, r#""kind":"sos""#);
    let patch = find(&net, 0, r#""to":3,"id":1,"#);
    let (seen, inst, refused) = (net.doctor().sos_seen, net.owner().installs, net.owner().refusals);
    let now = net.now;
    let o = net.eps[0].ml.on_frame(LinkKind::Ethernet, &sos, now); net.push(0, o);
    let o = net.eps[2].ml.on_frame(LinkKind::WiFi, &patch, now); net.push(2, o);
    net.run_until(net.now + 2000, |_| false);
    assert!(net.events(0).contains("REJECT rpc src=3 code=401 reason=Replay"), "{}", net.events(0));
    assert!(net.events(2).contains("REJECT rpc src=1 code=401 reason=Replay"), "{}", net.events(2));
    assert_eq!((net.doctor().sos_seen, net.owner().installs, net.owner().refusals, net.owner().ignored), (seen, inst, refused, 0));
    assert_eq!(net.owner().slot.status().generation, 2);
    // The latest request of a lane replayed byte-for-byte is the S4 exact-retry case: answered from the cache, never delivered twice.
    let last = net.tap.iter().rev().find(|(f, _, fr, _)| *f == 1 && fr.windows(9).any(|w| w == b"\"to\":3,\"i")).map(|t| t.2.clone()).unwrap();
    let delivered = net.eps[2].ml.node.inbox.len();
    let now = net.now;
    let o = net.eps[2].ml.on_frame(LinkKind::Ethernet, &last, now); net.push(2, o);
    net.run_until(net.now + 500, |_| false);
    assert_eq!(net.eps[2].ml.node.inbox.len(), delivered);
}

#[test]
fn f4_witness_disagreement_rolls_back() {
    let mut net = Net::new(DoctorMode::Good, OwnerFaults { wrong_claim_witness: true }, 50);
    assert!(net.run_until(20_000, |n| n.owner().state == OwnerState::RolledBack && n.verification().state == "ROLLED_BACK"));
    let st = net.owner().slot.status();
    assert_eq!((st.active, st.generation), (Bank::A, 3), "rollback is a new generation");
    assert_eq!(st.crc32, st.bank_a);
    assert!(net.log(1).contains("VERIFY DISAGREE gen=2") && net.log(1).contains("reason=witness-hash"));
    // S8: the Owner's rollback reason is "witness-hash" (internal status text), never "witness-witness-hash".
    assert!(net.log(2).contains("DISAGREE from witness gen=2 reason=witness-hash"), "{}", net.log(2));
    assert!(net.run_until(net.now + 3000, |n| n.doctor().result.as_deref() == Some("ROLLBACK")));
    for n in 0..3 { assert!(!net.log(n).contains("witness-witness-"), "node {} log: {}", n + 1, net.log(n)); }
    let json = net.witness().status_json(net.now, 2).unwrap();
    assert!(!json.contains("witness-witness-"), "{json}");
    let json = net.witness().status_json(net.now, 2).unwrap();
    assert!(json.contains(r#""state":"ROLLED_BACK","owner":3,"slot":"tps_bar","bank":"A","gen":3"#), "{json}");
    assert_eq!(net.owner().rollbacks, 1);
}

#[test]
fn f5a_doctor_drops_mid_patch_then_recovers() {
    let mut net = Net::new(DoctorMode::Good, OwnerFaults::default(), 300);
    assert!(net.run_until(20_000, |n| n.doctor().sos_seen == 1));
    net.set_dark(0, true);
    let t = net.now;
    assert!(net.run_until(t + PATCH_DUE_MS + 1500, |n| n.log(2).contains("TIMEOUT wait=patch")));
    let st = net.owner().slot.status();
    assert_eq!((st.active, st.generation, net.owner().installs), (Bank::A, 1, 0), "no half swap while the Doctor is gone");
    net.set_dark(0, false);
    assert!(net.run_until(net.now + 20_000, Net::healed), "{}", net.log(2));
    assert_eq!((net.owner().installs, net.owner().slot.status().generation), (1, 2));
}

#[test]
fn f5b_witness_drops_mid_verify_then_recovers() {
    let mut net = Net::new(DoctorMode::Good, OwnerFaults::default(), 50);
    assert!(net.run_until(20_000, |n| n.owner().installs == 1));
    net.set_dark(1, true);
    let t = net.now;
    assert!(net.run_until(t + 6000, |n| n.log(2).contains("TIMEOUT wait=verdict")));
    assert_eq!(net.owner().state, OwnerState::AwaitVerdict);
    net.set_dark(1, false);
    assert!(net.run_until(net.now + 20_000, Net::healed), "{}", net.log(2));
    assert_eq!((net.owner().installs, net.owner().rollbacks, net.verification().state), (1, 0, "VERIFIED"));
}

#[test]
fn f6_tb_link_killed_mid_patch_fails_over_to_eth() {
    let mut net = Net::new(DoctorMode::Good, OwnerFaults::default(), 400);
    assert!(net.run_until(20_000, |n| n.doctor().sos_seen == 1));
    assert!(net.log(2).contains("link=TB text=\"SOS tps_bar\""), "{}", net.log(2));
    net.set_link(LinkKind::Thunderbolt, false);
    assert!(net.run_until(net.now + 20_000, Net::healed));
    assert!(net.log(0).contains("link=ETH text=\"PATCH 1/1\""), "{}", net.log(0));
    assert!(net.log(2).contains("link=ETH text=\"WITNESS 1/1\""));
    assert!(net.events(2).contains("SWITCH"));
    assert_eq!((net.owner().installs, net.doctor().patches, net.verification().state), (1, 1, "VERIFIED"));
}

#[test]
fn f6b_tb_blackholed_mid_patch_fails_over_by_timeout() {
    let mut net = Net::new(DoctorMode::Good, OwnerFaults::default(), 400);
    assert!(net.run_until(20_000, |n| n.doctor().sos_seen == 1));
    net.blackhole[rank(LinkKind::Thunderbolt)] = true;
    assert!(net.run_until(net.now + 20_000, Net::healed), "{}", net.log(2));
    assert!(net.events(0).contains("reason=Timeout"), "{}", net.events(0));
    assert_eq!((net.owner().installs, net.doctor().patches), (1, 1));
}
