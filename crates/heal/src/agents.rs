//! The three S7 roles as pure state machines over S7 texts (no I/O; the [crate::endpoint::Endpoint] moves texts in
//! and out of the signed SWM1 transport). Times are ms of the caller's clock.

use crate::wire::{chunks, Msg, Reassembly};
use std::fmt::Write as _;
use swarmhud_proto::{Kind, Role, StatusHead, Health};
use swarmhud_repair::fixtures::{BUGGY_WASM, CANONICAL_WASM};
use swarmhud_repair::{oracle, Bank, RepairSlot, SignedModule, TestReport, FULL};
use swarmhud_signing::sha::{hex, sha256};

/// Doctor node id.
pub const DOCTOR: u8 = 1;
/// Witness node id.
pub const WITNESS: u8 = 2;
/// Owner node id.
pub const OWNER: u8 = 3;
/// Owner waits this long for a patch after its SOS was queued, then sends a fresh SOS.
pub const PATCH_DUE_MS: u64 = 4000;
/// Owner waits this long for the Witness verdict, then re-sends the module and claim.
pub const VERDICT_DUE_MS: u64 = 4000;
/// Attempts per incident (repair crate MAX_ATTEMPTS).
pub const MAX_ATTEMPTS: u32 = swarmhud_repair::MAX_ATTEMPTS as u32;
/// Inputs reported in the SOS (5 failing vectors are picked from these).
pub const PROBE: [u32; 9] = [25, 100, 500, 1250, 2000, 2499, 1, 2500, 0];

/// One outgoing S7 text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Out {
    /// Destination node.
    pub dst: u8,
    /// SWM1 message kind.
    pub kind: Kind,
    /// Text.
    pub text: String,
}

/// A role.
pub trait Agent: Send {
    /// A verified, delivered message (from the transport inbox).
    fn on_msg(&mut self, from: u8, kind: Kind, text: &str, now: u64);
    /// Timers.
    fn tick(&mut self, now: u64);
    /// Take queued texts.
    fn drain_out(&mut self) -> Vec<Out>;
    /// Take log lines.
    fn drain_log(&mut self) -> Vec<String>;
    /// GET /swarm/status body, for roles that serve it.
    fn status_json(&self, _now: u64, _peers: u32) -> Option<String> { None }
    /// For inspection (tests, sim summaries).
    fn as_any(&self) -> &dyn std::any::Any;
}

fn bank(b: Bank) -> &'static str { match b { Bank::A => "A", Bank::B => "B" } }
/// Owner rollback reason for a Witness DISAGREE detail: "witness-" plus the detail, without doubling a detail that
/// already names the witness (S8: "witness-hash", never "witness-witness-hash").
pub fn witness_reason(detail: &str) -> String {
    if detail.starts_with("witness-") { detail.to_string() } else { format!("witness-{detail}") }
}

fn short(e: &swarmhud_repair::RepairError) -> String {
    let s = format!("{e:?}");
    let s: String = s.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).take(6).collect::<Vec<_>>().join("-")
}

/// Owner fault injection (live checks).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OwnerFaults {
    /// Send the Witness a CLAIM whose witness hash is wrong (forces a DISAGREE and a rollback).
    pub wrong_claim_witness: bool,
}

/// Owner state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerState {
    /// Before the self-test.
    Boot,
    /// SOS sent, waiting for a patch.
    AwaitPatch,
    /// Patch installed, waiting for the Witness.
    AwaitVerdict,
    /// Witness agreed.
    Healed,
    /// Witness disagreed (or never answered): rolled back.
    RolledBack,
    /// Gave up after MAX_ATTEMPTS (slot unchanged since the last good state).
    Failed,
}

/// Owner (node 3): factory image with the staged tps_bar bug, self-test, SOS, install, notify Witness.
pub struct Owner {
    /// The real S6 slot.
    pub slot: RepairSlot,
    /// Fault injection.
    pub faults: OwnerFaults,
    /// State.
    pub state: OwnerState,
    /// Self-test report of the factory image.
    pub selftest: Option<TestReport>,
    /// Successful installs.
    pub installs: u32,
    /// Refused patches.
    pub refusals: u32,
    /// Rollbacks.
    pub rollbacks: u32,
    /// Patches ignored (not waiting for one).
    pub ignored: u32,
    selftest_at: u64,
    since: u64,
    attempts: u32,
    w_attempts: u32,
    patch: Reassembly,
    sos: Option<String>,
    out: Vec<Out>,
    log: Vec<String>,
}

impl Owner {
    /// Boot with the factory (buggy) image signed by the swarm repair key in bank A, generation 1.
    pub fn new(key: [u8; 32], faults: OwnerFaults, selftest_at: u64) -> Result<Owner, swarmhud_repair::RepairError> {
        let slot = RepairSlot::open(key, None)?;
        let f = slot.seed(SignedModule::sign(&key, BUGGY_WASM.to_vec()))?;
        let log = vec![format!("0 S7 BOOT bank={} gen={} crc={:08x} image=factory src=x/2500*100", bank(f.bank), f.generation, f.crc32)];
        Ok(Owner { slot, faults, state: OwnerState::Boot, selftest: None, installs: 0, refusals: 0, rollbacks: 0, ignored: 0, selftest_at,
            since: 0, attempts: 0, w_attempts: 0, patch: Reassembly::default(), sos: None, out: Vec::new(), log })
    }

    fn say(&mut self, now: u64, s: String) { self.log.push(format!("{now} S7 {s}")); }

    fn send_sos(&mut self, now: u64) {
        if let Some(t) = self.sos.clone() { self.out.push(Out { dst: DOCTOR, kind: Kind::Sos, text: t }); }
        self.state = OwnerState::AwaitPatch;
        self.since = now;
        self.attempts += 1;
        self.say(now, format!("SOS queued dst=1 attempt={}", self.attempts));
    }

    fn send_witness(&mut self, now: u64) {
        let st = self.slot.status();
        let Some(m) = self.slot.signed(st.active) else { return };
        for t in chunks("WITNESS", &m) { self.out.push(Out { dst: WITNESS, kind: Kind::Note, text: t }); }
        let mut w = hex(&sha256(&m.wasm));
        if self.faults.wrong_claim_witness { w = format!("{}{}", if w.starts_with('0') { "1" } else { "0" }, &w[1..]); }
        let claim = Msg::Claim { bank: bank(st.active).into(), gen: st.generation, crc: st.crc32.unwrap_or(0), witness: w };
        self.out.push(Out { dst: WITNESS, kind: Kind::Note, text: claim.text() });
        self.since = now;
        self.w_attempts += 1;
        self.say(now, format!("NOTIFY witness dst=2 bank={} gen={} crc={:08x} attempt={}{}", bank(st.active), st.generation, st.crc32.unwrap_or(0), self.w_attempts,
            if self.faults.wrong_claim_witness { " fault=wrong-claim-witness" } else { "" }));
    }

    fn result(&mut self, state: &str, detail: &str) {
        let st = self.slot.status();
        let r = Msg::Result { state: state.into(), bank: bank(st.active).into(), gen: st.generation, crc: st.crc32.unwrap_or(0), detail: detail.into() };
        self.out.push(Out { dst: DOCTOR, kind: Kind::Result, text: r.text() });
    }

    fn rollback(&mut self, now: u64, reason: &str) {
        match self.slot.rollback() {
            Ok(st) => {
                self.rollbacks += 1;
                self.state = OwnerState::RolledBack;
                self.say(now, format!("ROLLBACK bank={} gen={} crc={:08x} reason={reason}", bank(st.active), st.generation, st.crc32.unwrap_or(0)));
                let n = Msg::Rollback { bank: bank(st.active).into(), gen: st.generation, crc: st.crc32.unwrap_or(0), reason: reason.into() };
                self.out.push(Out { dst: WITNESS, kind: Kind::Note, text: n.text() });
                self.result("ROLLBACK", reason);
            }
            Err(e) => { self.state = OwnerState::Failed; self.say(now, format!("ROLLBACK-FAILED reason={}", short(&e))); }
        }
    }

    fn install(&mut self, now: u64, m: Option<SignedModule>) {
        let before = self.slot.status();
        let r = match m { Some(m) => self.slot.install(m), None => Err(swarmhud_repair::RepairError::Malformed("patch chunks".into())) };
        match r {
            Ok(i) => {
                self.installs += 1;
                self.say(now, format!("INSTALL bank={}->{} gen={}->{} crc={:08x}->{:08x} forward={}/{} reverse={}/{} vectors_ms={:.1}",
                    bank(before.active), bank(i.bank), before.generation, i.generation, before.crc32.unwrap_or(0), i.crc32,
                    i.report.forward_pass, i.report.total, i.report.reverse_pass, i.report.total, i.vector_time.as_secs_f64() * 1e3));
                self.state = OwnerState::AwaitVerdict;
                self.w_attempts = 0;
                self.send_witness(now);
            }
            Err(e) => {
                self.refusals += 1;
                let after = self.slot.status();
                let detail = match &e { swarmhud_repair::RepairError::TestFailed(r) => format!("TestFailed-{}/{}", r.total - r.forward_pass, r.total), e => short(e) };
                self.say(now, format!("REFUSE patch reason={detail} bank={} gen={} crc={:08x} unchanged={}", bank(after.active), after.generation, after.crc32.unwrap_or(0), after == before));
                self.result("REFUSED", &detail);
                self.since = now;
                if self.attempts >= MAX_ATTEMPTS { self.state = OwnerState::Failed; self.say(now, "GIVE-UP attempts exhausted".into()); }
            }
        }
    }
}

impl Agent for Owner {
    fn on_msg(&mut self, from: u8, _kind: Kind, text: &str, now: u64) {
        match (from, Msg::parse(text)) {
            (DOCTOR, Some(Msg::Patch { part, total, data })) => {
                if self.state != OwnerState::AwaitPatch { self.ignored += 1; self.say(now, format!("IGNORE patch part={part}/{total} state={:?}", self.state)); return; }
                if let Some(m) = self.patch.push(part, total, &data) {
                    self.say(now, format!("PATCH received parts={total}"));
                    self.install(now, m);
                }
            }
            (WITNESS, Some(Msg::Verdict { agree, gen, crc, detail })) => {
                if self.state != OwnerState::AwaitVerdict { self.say(now, format!("IGNORE verdict state={:?}", self.state)); return; }
                let st = self.slot.status();
                if agree && gen == st.generation && crc == st.crc32 {
                    self.state = OwnerState::Healed;
                    self.say(now, format!("HEALED bank={} gen={} crc={:08x} witness=AGREE {detail}", bank(st.active), st.generation, st.crc32.unwrap_or(0)));
                    self.result("HEALED", "witness-agree");
                } else {
                    let reason = if agree { "verdict-mismatch".to_string() } else { witness_reason(&detail) };
                    self.say(now, format!("DISAGREE from witness gen={gen} reason={reason}"));
                    self.rollback(now, &reason);
                }
            }
            (f, m) => self.say(now, format!("IGNORE from={f} text={:?}", m.map(|_| "unexpected").unwrap_or("unparsed"))),
        }
    }

    fn tick(&mut self, now: u64) {
        match self.state {
            OwnerState::Boot if now >= self.selftest_at => {
                match self.slot.self_test() {
                    Ok(r) => {
                        self.selftest = Some(r);
                        let st = self.slot.status();
                        self.say(now, format!("SELFTEST bank={} gen={} forward={}/{} reverse={}/{} failed={}", bank(st.active), st.generation, r.forward_pass, r.total, r.reverse_pass, r.total, r.total - r.forward_pass));
                        if r.ok() { self.state = OwnerState::Healed; return; }
                        let vectors: Vec<(u32, u32, u32)> = PROBE.iter().filter_map(|&x| {
                            let got = self.slot.tps_bar(x).ok()?.value;
                            (got != oracle(x)).then_some((x, oracle(x), got))
                        }).take(5).collect();
                        let sos = Msg::Sos { fail: r.total - r.forward_pass, total: FULL + 1, bank: bank(st.active).into(), gen: st.generation,
                            crc: st.crc32.unwrap_or(0), src: "x/2500*100".into(), vectors };
                        self.sos = Some(sos.text());
                        self.send_sos(now);
                    }
                    Err(e) => { self.state = OwnerState::Failed; self.say(now, format!("SELFTEST-ERROR {}", short(&e))); }
                }
            }
            OwnerState::AwaitPatch if now.saturating_sub(self.since) >= PATCH_DUE_MS => {
                if self.attempts >= MAX_ATTEMPTS { self.state = OwnerState::Failed; self.say(now, "TIMEOUT wait=patch GIVE-UP slot unchanged".into()); return; }
                self.say(now, format!("TIMEOUT wait=patch after={}ms slot unchanged, new SOS", now - self.since));
                self.send_sos(now);
            }
            OwnerState::AwaitVerdict if now.saturating_sub(self.since) >= VERDICT_DUE_MS => {
                if self.w_attempts >= MAX_ATTEMPTS { self.say(now, "TIMEOUT wait=verdict GIVE-UP".into()); self.rollback(now, "witness-silent"); return; }
                self.say(now, format!("TIMEOUT wait=verdict after={}ms, re-notify witness", now - self.since));
                self.send_witness(now);
            }
            _ => {}
        }
    }

    fn drain_out(&mut self) -> Vec<Out> { std::mem::take(&mut self.out) }
    fn drain_log(&mut self) -> Vec<String> { std::mem::take(&mut self.log) }
    fn as_any(&self) -> &dyn std::any::Any { self }
}

/// Doctor behaviour (live checks).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoctorMode {
    /// Canonical fix.
    Good,
    /// First patch is the buggy module (refused by the Owner's vectors), then the canonical fix.
    BadFirst,
    /// First patch is signed with a wrong repair key (refused: BadMac), then the canonical fix.
    ForgeFirst,
}

/// Doctor (node 1): verifies the SOS (transport) and answers with a signed fixture patch (no live codegen in S7).
pub struct Doctor {
    key: [u8; 32],
    mode: DoctorMode,
    think_ms: u64,
    /// SOS messages received.
    pub sos_seen: u32,
    /// Patches queued.
    pub patches: u32,
    /// Last RESULT text.
    pub result: Option<String>,
    pending: Option<(u64, SignedModule, &'static str)>,
    last: Option<SignedModule>,
    out: Vec<Out>,
    log: Vec<String>,
}

impl Doctor {
    /// A Doctor with the swarm repair key; think_ms delays each patch (stands in for patch generation time).
    pub fn new(key: [u8; 32], mode: DoctorMode, think_ms: u64) -> Doctor {
        Doctor { key, mode, think_ms, sos_seen: 0, patches: 0, result: None, pending: None, last: None, out: Vec::new(), log: Vec::new() }
    }
    fn say(&mut self, now: u64, s: String) { self.log.push(format!("{now} S7 {s}")); }
    fn make(&self, first: bool) -> (SignedModule, &'static str) {
        match (self.mode, first) {
            (DoctorMode::BadFirst, true) => (SignedModule::sign(&self.key, BUGGY_WASM.to_vec()), "fixture=buggy x/2500*100 (fault injection)"),
            (DoctorMode::ForgeFirst, true) => { let mut k = self.key; k[0] ^= 0x5a; (SignedModule::sign(&k, CANONICAL_WASM.to_vec()), "fixture=canonical signed with a WRONG key (fault injection)") }
            _ => (SignedModule::sign(&self.key, CANONICAL_WASM.to_vec()), "fixture=canonical x*100/2500"),
        }
    }
}

impl Agent for Doctor {
    fn on_msg(&mut self, from: u8, kind: Kind, text: &str, now: u64) {
        match (from, kind, Msg::parse(text)) {
            (OWNER, Kind::Sos, Some(Msg::Sos { fail, total, bank, gen, crc, src, vectors })) => {
                self.sos_seen += 1;
                self.say(now, format!("SOS verified from=3 fail={fail}/{total} bank={bank} gen={gen} crc={crc:08x} src={src} vectors={}", vectors.len()));
                if self.pending.is_some() { self.say(now, "SOS duplicate: patch already in preparation".into()); return; }
                if let Some(m) = self.last.clone() {
                    self.say(now, "SOS repeated: re-sending the last signed patch".into());
                    for t in chunks("PATCH", &m) { self.out.push(Out { dst: OWNER, kind: Kind::Note, text: t }); }
                    return;
                }
                let (m, what) = self.make(true);
                self.pending = Some((now + self.think_ms, m, what));
                self.say(now, "PATCH preparing (explanation: none, no local engine in S7)".into());
            }
            (OWNER, Kind::Result, Some(Msg::Result { state, bank, gen, crc, detail })) => {
                self.say(now, format!("RESULT from=3 state={state} bank={bank} gen={gen} crc={crc:08x} detail={detail}"));
                self.result = Some(state.clone());
                if state == "REFUSED" && self.pending.is_none() {
                    let (m, what) = self.make(false);
                    self.pending = Some((now + self.think_ms, m, what));
                    self.say(now, "PATCH preparing corrected patch after REFUSED".into());
                }
            }
            (f, k, _) => self.say(now, format!("IGNORE from={f} kind={}", k.as_str())),
        }
    }
    fn tick(&mut self, now: u64) {
        if let Some((due, _, _)) = &self.pending {
            if now >= *due {
                let (_, m, what) = self.pending.take().unwrap_or_else(|| unreachable!());
                let c = chunks("PATCH", &m);
                self.patches += 1;
                self.say(now, format!("PATCH signed {what} bytes={} witness={} crc={:08x} parts={}", m.wasm.len(), &hex(&m.witness)[..16], m.crc32(), c.len()));
                for t in c { self.out.push(Out { dst: OWNER, kind: Kind::Note, text: t }); }
                self.last = Some(m);
            }
        }
    }
    fn drain_out(&mut self) -> Vec<Out> { std::mem::take(&mut self.out) }
    fn drain_log(&mut self) -> Vec<String> { std::mem::take(&mut self.log) }
    fn as_any(&self) -> &dyn std::any::Any { self }
}

/// What the Witness last concluded about the Owner's slot.
#[derive(Clone, Debug, PartialEq)]
pub struct Verification {
    /// IDLE, VERIFIED, DISAGREE or ROLLED_BACK.
    pub state: &'static str,
    /// Bank the Owner claims active.
    pub bank: String,
    /// Generation.
    pub gen: u64,
    /// CRC32.
    pub crc: u32,
    /// SHA-256 witness hash of the module checked.
    pub witness: String,
    /// Forward vectors passed.
    pub forward: u32,
    /// Reverse vectors passed.
    pub reverse: u32,
    /// Why not verified.
    pub reason: String,
    /// Verdicts sent.
    pub verdicts: u32,
    /// When (ms).
    pub at_ms: u64,
    /// Verify duration (ms).
    pub verify_ms: f64,
}

/// Witness (node 2): independent re-verification in its own sandbox and GET /swarm/status.
pub struct Witness {
    key: [u8; 32],
    verifier: RepairSlot,
    buf: Reassembly,
    module: Option<Option<SignedModule>>,
    /// Last verification.
    pub record: Verification,
    boot_ms: u64,
    out: Vec<Out>,
    log: Vec<String>,
}

impl Witness {
    /// A Witness with the swarm repair key.
    pub fn new(key: [u8; 32], boot_ms: u64) -> Result<Witness, swarmhud_repair::RepairError> {
        Ok(Witness { key, verifier: RepairSlot::open(key, None)?, buf: Reassembly::default(), module: None,
            record: Verification { state: "IDLE", bank: String::new(), gen: 0, crc: 0, witness: String::new(), forward: 0, reverse: 0, reason: String::new(), verdicts: 0, at_ms: 0, verify_ms: 0.0 },
            boot_ms, out: Vec::new(), log: Vec::new() })
    }
    fn say(&mut self, now: u64, s: String) { self.log.push(format!("{now} S7 {s}")); }

    fn check(&self, m: &Option<SignedModule>, crc: u32, witness: &str) -> Result<TestReport, String> {
        let m = m.as_ref().ok_or("module-unreadable")?;
        m.verify(&self.key).map_err(|e| short(&e))?;
        if hex(&sha256(&m.wasm)) != witness { return Err("witness-hash".into()); }
        if m.crc32() != crc { return Err("crc32".into()); }
        let module = self.verifier.sandbox().compile(&m.wasm).map_err(|e| short(&e))?;
        let r = self.verifier.run_vectors(&module).map_err(|e| short(&e))?;
        if !r.ok() { return Err(format!("vectors-{}/{}", r.total - r.forward_pass, r.total)); }
        Ok(r)
    }
}

impl Agent for Witness {
    fn on_msg(&mut self, from: u8, _kind: Kind, text: &str, now: u64) {
        match (from, Msg::parse(text)) {
            (OWNER, Some(Msg::Witness { part, total, data })) => { if let Some(m) = self.buf.push(part, total, &data) { self.module = Some(m); } }
            (OWNER, Some(Msg::Claim { bank, gen, crc, witness })) => {
                let t = std::time::Instant::now();
                let m = self.module.take().unwrap_or(None);
                let r = self.check(&m, crc, &witness);
                let ms = t.elapsed().as_secs_f64() * 1e3;
                self.record.verdicts += 1;
                let (verdict, state, reason, f, rv) = match &r {
                    Ok(r) => (Msg::Verdict { agree: true, gen, crc: Some(crc), detail: format!("fwd={} rev={}", r.forward_pass, r.reverse_pass) }, "VERIFIED", String::new(), r.forward_pass, r.reverse_pass),
                    Err(e) => (Msg::Verdict { agree: false, gen, crc: None, detail: e.clone() }, "DISAGREE", e.clone(), 0, 0),
                };
                self.record = Verification { state, bank, gen, crc, witness, forward: f, reverse: rv, reason, verdicts: self.record.verdicts, at_ms: now, verify_ms: ms };
                self.say(now, format!("VERIFY {} gen={gen} crc={crc:08x} forward={f} reverse={rv} verify_ms={ms:.1}{}", if r.is_ok() { "AGREE" } else { "DISAGREE" },
                    r.as_ref().err().map(|e| format!(" reason={e}")).unwrap_or_default()));
                self.out.push(Out { dst: OWNER, kind: Kind::Note, text: verdict.text() });
            }
            (OWNER, Some(Msg::Rollback { bank, gen, crc, reason })) => {
                self.say(now, format!("ROLLBACK noted bank={bank} gen={gen} crc={crc:08x} reason={reason}"));
                self.record = Verification { state: "ROLLED_BACK", bank, gen, crc, reason, at_ms: now, ..self.record.clone() };
            }
            (f, _) => self.say(now, format!("IGNORE from={f}")),
        }
    }
    fn tick(&mut self, _now: u64) {}
    fn drain_out(&mut self) -> Vec<Out> { std::mem::take(&mut self.out) }
    fn drain_log(&mut self) -> Vec<String> { std::mem::take(&mut self.log) }
    fn as_any(&self) -> &dyn std::any::Any { self }

    fn status_json(&self, now: u64, peers: u32) -> Option<String> {
        let head = StatusHead { id: WITNESS, role: Role::Witness, health: Health::Healthy, fault_code: 0 };
        let mut s = head.json_prefix();
        let _ = write!(s, ",\"model_ready\":false,\"sim\":true,\"profile\":\"CPU_SIM\",\"infer\":0,\"uptime_ms\":{},\"peer_count\":{peers}", now.saturating_sub(self.boot_ms));
        s.push_str(",\"sample_age_ms\":null,\"die_c\":null,\"temp_src\":null,\"pstate\":null,\"pstate_age_ms\":null,\"gpu_busy_pct\":null,\"busy_src\":null,\"vram_total_mib\":null,\"vram_used_mib\":null,\"tps10\":null,\"tps_age_ms\":null,\"sample_id\":null,\"bar_pct\":null,\"sample_gen\":null,\"ctx_pos\":null,\"ctx_max\":null,\"slot\":null,\"gen\":null,\"crc32\":null,\"incident\":null,\"attempt\":null,\"tested\":null,\"max_gap_ms\":null");
        let r = &self.record;
        let q = |v: &str| if v.is_empty() { "null".to_string() } else { format!("\"{v}\"") };
        let _ = write!(s, ",\"verify\":{{\"state\":\"{}\",\"owner\":{OWNER},\"slot\":\"tps_bar\",\"bank\":{},\"gen\":{},\"crc32\":{},\"witness_sha256\":{},\"forward\":{},\"reverse\":{},\"inputs\":{},\"reason\":{},\"verdicts\":{},\"at_ms\":{},\"verify_ms\":{:.1}}}}}",
            r.state, q(&r.bank), r.gen, if r.state == "IDLE" { "null".into() } else { format!("\"{:08x}\"", r.crc) }, q(&r.witness), r.forward, r.reverse, FULL + 1, q(&r.reason), r.verdicts, r.at_ms, r.verify_ms);
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::witness_reason;

    #[test]
    fn witness_reason_is_not_doubled() {
        assert_eq!(witness_reason("witness-hash"), "witness-hash");
        assert_eq!(witness_reason("crc32"), "witness-crc32");
        assert_eq!(witness_reason("vectors-2475/2501"), "witness-vectors-2475/2501");
        assert_eq!(witness_reason("module-unreadable"), "witness-module-unreadable");
        for d in ["witness-hash", "crc32", "BadMac", "vectors-1/2501"] { assert!(!witness_reason(d).contains("witness-witness-"), "{d}"); }
    }
}
