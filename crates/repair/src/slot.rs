//! The A/B slot: two banks, an atomic active pointer, generation + CRC32, rollback and atomic persistence.
//!
//! install(): verify signature + witness (before compiling) -> compile + import/export checks -> 2,501 forward and
//! 2,501 reverse vectors against the oracle, each in a fresh sandboxed instance -> persist (tmp + fsync + rename +
//! dir fsync) -> flip the active pointer. Any failure leaves both banks, the pointer, the generation and the file
//! untouched. Readers take an Arc snapshot of the active bank under a short read lock and never wait for an install.
//! Generation increases on every activation (install or rollback). The app binary is never patched.

use crate::crc32::crc32;
use crate::sandbox::Sandbox;
use crate::signed::SignedModule;
use crate::{oracle, Bank, RepairError, TestReport, FULL};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use swarmhud_signing::sha::{hex, unhex};
use wasmtime::Module;

/// State file header line.
pub const STATE_MAGIC: &str = "SWHUD-REPAIR-STATE 1";

struct Loaded { signed: SignedModule, module: Module, crc32: u32 }

#[derive(Clone)]
struct Banks { a: Option<Arc<Loaded>>, b: Option<Arc<Loaded>>, active: Bank, generation: u64 }

impl Banks {
    fn get(&self, b: Bank) -> &Option<Arc<Loaded>> { match b { Bank::A => &self.a, Bank::B => &self.b } }
    fn set(&mut self, b: Bank, l: Arc<Loaded>) { match b { Bank::A => self.a = Some(l), Bank::B => self.b = Some(l) } }
}

struct View { bank: Bank, generation: u64, module: Option<Module> }

/// One tps_bar answer and the bank that produced it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    /// Bar percentage.
    pub value: u32,
    /// Bank that answered.
    pub bank: Bank,
    /// Generation of that bank's activation.
    pub generation: u64,
}

/// Slot state (what the HUD would show).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotStatus {
    /// Active bank.
    pub active: Bank,
    /// Activation counter.
    pub generation: u64,
    /// CRC32 of the active bank module, if one is active.
    pub crc32: Option<u32>,
    /// CRC32 of bank A, if loaded.
    pub bank_a: Option<u32>,
    /// CRC32 of bank B, if loaded.
    pub bank_b: Option<u32>,
}

/// Result of a successful install.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Installed {
    /// Bank now active.
    pub bank: Bank,
    /// New generation.
    pub generation: u64,
    /// CRC32 of the new active module.
    pub crc32: u32,
    /// Vector results (2501 + 2501).
    pub report: TestReport,
    /// Time for the 5,002 vectors.
    pub vector_time: Duration,
}

/// The sandboxed A/B hot-swap slot.
pub struct RepairSlot {
    sandbox: Sandbox,
    key: [u8; 32],
    path: Option<PathBuf>,
    view: RwLock<Arc<View>>,
    banks: Mutex<Banks>,
}

impl std::fmt::Debug for RepairSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "RepairSlot {{ {:?} }}", self.status()) }
}

fn view_of(b: &Banks) -> Arc<View> {
    let l = b.get(b.active);
    Arc::new(View { bank: b.active, generation: b.generation, module: l.as_ref().map(|l| l.module.clone()) })
}

impl RepairSlot {
    /// A slot keyed by the swarm repair key. With a path, an existing state file is reloaded and fully re-verified
    /// (state CRC32, HMAC, witness, compile, active CRC32, vectors); a tampered file is refused. A missing file
    /// starts empty (bank A active, generation 0, no module).
    pub fn open(key: [u8; 32], path: Option<PathBuf>) -> Result<RepairSlot, RepairError> {
        let sandbox = Sandbox::new()?;
        let banks = match &path {
            Some(p) if p.exists() => {
                let bytes = fs::read(p).map_err(|e| RepairError::Persist(format!("read {}: {e}", p.display())))?;
                decode(&bytes, Some(&key), &sandbox)?.0
            }
            _ => Banks { a: None, b: None, active: Bank::A, generation: 0 },
        };
        let view = RwLock::new(view_of(&banks));
        Ok(RepairSlot { sandbox, key, path, view, banks: Mutex::new(banks) })
    }

    /// The sandbox (for measurements).
    pub fn sandbox(&self) -> &Sandbox { &self.sandbox }

    /// tps_bar from the active bank, in a fresh sandboxed instance.
    pub fn tps_bar(&self, x: u32) -> Result<Reading, RepairError> {
        let v = self.view.read().unwrap_or_else(|p| p.into_inner()).clone();
        let m = v.module.as_ref().ok_or(RepairError::Empty)?;
        Ok(Reading { value: self.sandbox.call(m, x)?, bank: v.bank, generation: v.generation })
    }

    /// Current state.
    pub fn status(&self) -> SlotStatus {
        let b = self.banks.lock().unwrap_or_else(|p| p.into_inner());
        SlotStatus { active: b.active, generation: b.generation, crc32: b.get(b.active).as_ref().map(|l| l.crc32),
            bank_a: b.a.as_ref().map(|l| l.crc32), bank_b: b.b.as_ref().map(|l| l.crc32) }
    }

    /// 2,501 forward (0..=2500) and 2,501 reverse vectors, each call in a fresh instance. A trap or fault fails.
    pub fn run_vectors(&self, module: &Module) -> Result<TestReport, RepairError> { run_vectors_with(&self.sandbox, module) }

    /// S7 factory image: load a signed module into the EMPTY slot as bank A, generation 1, without the vector gate
    /// (it is what shipped; the self-test may then find it faulty, as the staged tps_bar bug). Size, signature,
    /// witness, compile and import checks still apply; the vector report is returned, not enforced. Note: a slot
    /// seeded with a failing module is not persisted-reloadable (open() refuses an active bank failing its vectors).
    pub fn seed(&self, signed: SignedModule) -> Result<Installed, RepairError> {
        let mut banks = self.banks.lock().unwrap_or_else(|p| p.into_inner());
        if banks.generation != 0 || banks.a.is_some() || banks.b.is_some() { return Err(RepairError::Fault("seed: slot is not empty".into())); }
        signed.verify(&self.key)?;
        let module = self.sandbox.compile(&signed.wasm)?;
        let t = Instant::now();
        let report = self.run_vectors(&module)?;
        let vector_time = t.elapsed();
        let crc = signed.crc32();
        let mut next = banks.clone();
        next.set(Bank::A, Arc::new(Loaded { signed, module, crc32: crc }));
        next.active = Bank::A;
        next.generation = 1;
        self.commit(&mut banks, next)?;
        Ok(Installed { bank: Bank::A, generation: 1, crc32: crc, report, vector_time })
    }

    /// Self-test of the ACTIVE bank: 2,501 forward + 2,501 reverse vectors (fresh instance per call).
    pub fn self_test(&self) -> Result<TestReport, RepairError> {
        let v = self.view.read().unwrap_or_else(|p| p.into_inner()).clone();
        let m = v.module.as_ref().ok_or(RepairError::Empty)?;
        run_vectors_with(&self.sandbox, m)
    }

    /// The signed module of a bank, if loaded (what the Owner forwards to the Witness).
    pub fn signed(&self, bank: Bank) -> Option<SignedModule> {
        let b = self.banks.lock().unwrap_or_else(|p| p.into_inner());
        b.get(bank).as_ref().map(|l| l.signed.clone())
    }

    /// Verify, test and activate a signed module in the inactive bank. On any error nothing changes.
    pub fn install(&self, signed: SignedModule) -> Result<Installed, RepairError> {
        let mut banks = self.banks.lock().unwrap_or_else(|p| p.into_inner());
        signed.verify(&self.key)?;
        let module = self.sandbox.compile(&signed.wasm)?;
        let t = Instant::now();
        let report = self.run_vectors(&module)?;
        let vector_time = t.elapsed();
        if !report.ok() { return Err(RepairError::TestFailed(report)); }
        let crc = signed.crc32();
        let mut next = banks.clone();
        let target = if banks.get(banks.active).is_none() { banks.active } else { banks.active.other() };
        next.set(target, Arc::new(Loaded { signed, module, crc32: crc }));
        next.active = target;
        next.generation = banks.generation + 1;
        self.commit(&mut banks, next)?;
        Ok(Installed { bank: target, generation: banks.generation, crc32: crc, report, vector_time })
    }

    /// Make the other (previously active) bank active again. Safe while readers call tps_bar.
    pub fn rollback(&self) -> Result<SlotStatus, RepairError> {
        {
            let mut banks = self.banks.lock().unwrap_or_else(|p| p.into_inner());
            let other = banks.active.other();
            if banks.get(other).is_none() { return Err(RepairError::NoRollback); }
            let mut next = banks.clone();
            next.active = other;
            next.generation = banks.generation + 1;
            self.commit(&mut banks, next)?;
        }
        Ok(self.status())
    }

    /// Persist first; only then swap the in-memory banks and publish the new active pointer.
    fn commit(&self, banks: &mut Banks, next: Banks) -> Result<(), RepairError> {
        if let Some(p) = &self.path { write_atomic(p, &encode(&next)).map_err(|e| RepairError::Persist(format!("{}: {e}", p.display())))?; }
        let view = view_of(&next);
        *banks = next;
        *self.view.write().unwrap_or_else(|p| p.into_inner()) = view;
        Ok(())
    }
}

/// tmp + write + fsync + rename + directory fsync.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    let dir = match path.parent() { Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(), _ => PathBuf::from(".") };
    File::open(dir)?.sync_all()
}

/// S8d: what the HUD shows for a live slot, read from the persisted state file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveSlot {
    /// Active bank.
    pub bank: Bank,
    /// Activation counter.
    pub generation: u64,
    /// CRC32 of the active bank module.
    pub crc32: u32,
    /// Self-test of the active bank just run on the reloaded module (2,501 forward + 2,501 reverse).
    pub report: TestReport,
}

/// S8d: read-only check of a persisted slot for the HUD (never writes, never installs). The state file gets the same
/// checks as [RepairSlot::open] (state CRC32, layout, witness, compile, active CRC32 and a fresh 2,501 + 2,501
/// self-test of the active bank). With a key the MAC is verified too; without one (the HUD does not read the Keychain)
/// a module must still carry a non-zero MAC and a matching SHA-256 witness. Ok(None) = no module active (generation 0).
/// A self-test failure is Err([RepairError::TestFailed]); a missing or unreadable file is Err([RepairError::Persist]).
pub fn read_live(path: &Path, key: Option<&[u8; 32]>) -> Result<Option<LiveSlot>, RepairError> {
    let bytes = fs::read(path).map_err(|e| RepairError::Persist(format!("read {}: {e}", path.display())))?;
    let sandbox = Sandbox::new()?;
    let (banks, report) = decode(&bytes, key, &sandbox)?;
    Ok(match (banks.get(banks.active), report) {
        (Some(l), Some(report)) => Some(LiveSlot { bank: banks.active, generation: banks.generation, crc32: l.crc32, report }),
        _ => None,
    })
}

fn bank_name(b: Bank) -> &'static str { match b { Bank::A => "A", Bank::B => "B" } }

fn encode(b: &Banks) -> Vec<u8> {
    let mut s = format!("{STATE_MAGIC}\nactive {}\ngeneration {}\ncrc32 {}\n", bank_name(b.active), b.generation,
        b.get(b.active).as_ref().map(|l| format!("{:08x}", l.crc32)).unwrap_or_else(|| "-".into()));
    for bank in [Bank::A, Bank::B] {
        match b.get(bank) {
            Some(l) => s.push_str(&format!("bank {} {} {} {}\n", bank_name(bank), hex(&l.signed.witness), hex(&l.signed.mac), hex(&l.signed.wasm))),
            None => s.push_str(&format!("bank {} -\n", bank_name(bank))),
        }
    }
    s.push_str(&format!("state-crc32 {:08x}\n", crc32(s.as_bytes())));
    s.into_bytes()
}

fn tampered(why: &str) -> RepairError { RepairError::Tampered(why.to_string()) }

fn decode(bytes: &[u8], key: Option<&[u8; 32]>, sandbox: &Sandbox) -> Result<(Banks, Option<TestReport>), RepairError> {
    let text = std::str::from_utf8(bytes).map_err(|_| tampered("not utf-8"))?;
    let body_end = text.trim_end_matches('\n').rfind('\n').map(|i| i + 1).ok_or_else(|| tampered("truncated"))?;
    let (body, last) = text.split_at(body_end);
    let want = last.trim_end().strip_prefix("state-crc32 ").ok_or_else(|| tampered("no state-crc32"))?;
    if want != format!("{:08x}", crc32(body.as_bytes())) { return Err(tampered("state-crc32 mismatch")); }
    let lines: Vec<&str> = body.lines().collect();
    if lines.len() != 6 || lines[0] != STATE_MAGIC { return Err(tampered("bad header")); }
    let active = match lines[1] { "active A" => Bank::A, "active B" => Bank::B, _ => return Err(tampered("bad active")) };
    let generation: u64 = lines[2].strip_prefix("generation ").and_then(|g| g.parse().ok()).ok_or_else(|| tampered("bad generation"))?;
    let crc_line = lines[3].strip_prefix("crc32 ").ok_or_else(|| tampered("bad crc32 line"))?;
    let mut banks = Banks { a: None, b: None, active, generation };
    for (i, bank) in [(4, Bank::A), (5, Bank::B)] {
        let f: Vec<&str> = lines[i].split(' ').collect();
        if f.len() < 3 || f[0] != "bank" || f[1] != bank_name(bank) { return Err(tampered("bad bank line")); }
        if f.len() == 3 && f[2] == "-" { continue; }
        if f.len() != 5 { return Err(tampered("bad bank line")); }
        let witness: [u8; 32] = unhex(f[2], 32).and_then(|v| v.try_into().ok()).ok_or_else(|| tampered("bad witness"))?;
        let mac: [u8; 32] = unhex(f[3], 32).and_then(|v| v.try_into().ok()).ok_or_else(|| tampered("bad mac"))?;
        if !f[4].len().is_multiple_of(2) { return Err(tampered("bad module hex")); }
        let wasm = unhex(f[4], f[4].len() / 2).ok_or_else(|| tampered("bad module hex"))?;
        let signed = SignedModule { wasm, witness, mac };
        match key { Some(k) => signed.verify(k)?, None => signed.verify_unkeyed()? }
        let module = sandbox.compile(&signed.wasm)?;
        let crc = signed.crc32();
        banks.set(bank, Arc::new(Loaded { signed, module, crc32: crc }));
    }
    let report = match banks.get(active) {
        Some(l) => {
            if crc_line != format!("{:08x}", l.crc32) { return Err(tampered("active crc32 mismatch")); }
            let r = run_vectors_with(sandbox, &l.module)?;
            if !r.ok() { return Err(RepairError::TestFailed(r)); }
            Some(r)
        }
        None => { if crc_line != "-" || generation != 0 { return Err(tampered("active bank empty")); } None }
    };
    Ok((banks, report))
}

fn run_vectors_with(sandbox: &Sandbox, module: &Module) -> Result<TestReport, RepairError> {
    let mut forward_pass = 0;
    for x in 0..=FULL { if sandbox.call(module, x)? == oracle(x) { forward_pass += 1; } }
    let mut reverse_pass = 0;
    for x in (0..=FULL).rev() { if sandbox.call(module, x)? == oracle(x) { reverse_pass += 1; } }
    Ok(TestReport { forward_pass, reverse_pass, total: FULL + 1 })
}
