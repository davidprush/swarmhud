//! Self-test and sandboxed A/B hot-swap repair slot.
//!
//! The slot is llm.asm's tps_bar (slot_tps.inc): tenths of a token/s in 0..=2500 to a bar percentage.
//! S1 kept the types, the [Slot] trait and the oracle. S6 adds the real slot, [slot::RepairSlot]: signed wasm
//! modules ([signed]) run in a wasmtime [sandbox] with no WASI and no imports, a 64 KiB memory cap and a fuel
//! limit; a patch only ever replaces the inactive bank of this slot, never the app, its files or macOS.
//! S8d: the HUD reads the persisted slot with [slot::read_live] and shows the approved live wording (S6-F2/F3-LIVE).
#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::fmt;

pub mod crc32;
pub mod fixtures;
pub mod sandbox;
pub mod signed;
pub mod slot;

pub use sandbox::{Sandbox, FUEL_PER_CALL, MAX_MODULE_BYTES, MEMORY_CAP_BYTES, TABLE_CAP_ELEMENTS};
pub use signed::{load_repair_key, repair_key, SignedModule};
pub use slot::{read_live, Installed, LiveSlot, Reading, RepairSlot, SlotStatus};

/// Why a module, a call or a state file was refused. Nothing changes in the slot on any of these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepairError {
    /// Module larger than [MAX_MODULE_BYTES].
    Oversized {
        /// Size seen.
        len: usize,
        /// Cap.
        max: usize,
    },
    /// No MAC.
    Unsigned,
    /// MAC does not verify under the swarm repair key.
    BadMac,
    /// Witness is not SHA-256 of the module.
    WitnessMismatch,
    /// Not a valid binary wasm module.
    Malformed(String),
    /// The module imports something (WASI, host functions, memories, tables, globals); listed module::name.
    Imports(Vec<String>),
    /// Missing or wrongly typed tps_bar export.
    BadExport(String),
    /// Fuel ran out (infinite loop or too much work).
    FuelExhausted,
    /// Wasm trap (stack overflow, division by zero, failed memory growth ...).
    Trap(String),
    /// Instantiation or limit failure (for example memory over the cap).
    Fault(String),
    /// Vectors failed; the active bank is unchanged.
    TestFailed(TestReport),
    /// No module is active.
    Empty,
    /// Nothing to roll back to.
    NoRollback,
    /// The state file could not be written or read.
    Persist(String),
    /// The state file failed its checks.
    Tampered(String),
}
impl fmt::Display for RepairError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for RepairError {}

/// Full-scale input (tps10).
pub const FULL: u32 = 2500;
/// Maximum attempts per incident.
pub const MAX_ATTEMPTS: u8 = 3;

/// Slot banks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bank {
    /// Bank A.
    A,
    /// Bank B.
    B,
}
impl Bank {
    /// The other bank.
    pub fn other(self) -> Bank { match self { Bank::A => Bank::B, Bank::B => Bank::A } }
}

/// Content digest used by the Witness check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Digest {
    /// CRC32 of the bank image.
    pub crc32: u32,
    /// SHA-256 of the bank image.
    pub sha256: [u8; 32],
}

/// Forward and reverse test result over all inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TestReport {
    /// Inputs that passed walking 0..=2500.
    pub forward_pass: u32,
    /// Inputs that passed walking 2500..=0.
    pub reverse_pass: u32,
    /// Inputs per direction (2501).
    pub total: u32,
}
impl TestReport {
    /// Both directions fully passed.
    pub fn ok(&self) -> bool { self.forward_pass == self.total && self.reverse_pass == self.total }
}

/// Slot errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlotError {
    /// Source rejected by the allowed grammar.
    Rejected(String),
    /// Build failed.
    Build(String),
    /// Candidate failed the tests; active bank unchanged.
    TestFailed(TestReport),
    /// Nothing to roll back to.
    NoRollback,
    /// Not implemented in this stage.
    Unimplemented,
}
impl fmt::Display for SlotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for SlotError {}

/// The A/B hot-swap slot.
pub trait Slot {
    /// Build source into a bank (normally the inactive one).
    fn build(&mut self, bank: Bank, source: &str) -> Result<(), SlotError>;
    /// Run forward and reverse tests on a bank.
    fn test(&mut self, bank: Bank) -> Result<TestReport, SlotError>;
    /// Atomically make the inactive bank active (only after a passing test). Returns the new active bank.
    fn swap(&mut self) -> Result<Bank, SlotError>;
    /// Return to the previously active bank.
    fn rollback(&mut self) -> Result<Bank, SlotError>;
    /// Digest of a bank, if built.
    fn digest(&self, bank: Bank) -> Option<Digest>;
    /// Currently active bank.
    fn active(&self) -> Bank;
}

/// Reference answer: floor(x * 100 / 2500), capped at 100.
pub fn oracle(x: u32) -> u32 { (x.min(FULL) * 100 / FULL).min(100) }

/// Test any candidate function over 0..=2500 forward and in reverse against [oracle].
pub fn run_oracle(candidate: impl Fn(u32) -> u32) -> TestReport {
    let forward_pass = (0..=FULL).filter(|&x| candidate(x) == oracle(x)).count() as u32;
    let reverse_pass = (0..=FULL).rev().filter(|&x| candidate(x) == oracle(x)).count() as u32;
    TestReport { forward_pass, reverse_pass, total: FULL + 1 }
}

/// S1 stub slot: always bank A, refuses builds.
#[derive(Debug, Default)]
pub struct UnimplementedSlot;

impl Slot for UnimplementedSlot {
    fn build(&mut self, _bank: Bank, _source: &str) -> Result<(), SlotError> { Err(SlotError::Unimplemented) }
    fn test(&mut self, _bank: Bank) -> Result<TestReport, SlotError> { Err(SlotError::Unimplemented) }
    fn swap(&mut self) -> Result<Bank, SlotError> { Err(SlotError::Unimplemented) }
    fn rollback(&mut self) -> Result<Bank, SlotError> { Err(SlotError::NoRollback) }
    fn digest(&self, _bank: Bank) -> Option<Digest> { None }
    fn active(&self) -> Bank { Bank::A }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn staged_bug_fails_2475_of_2501() {
        let r = run_oracle(|x| x / 2500 * 100);
        assert_eq!(r.total, 2501);
        assert_eq!(r.total - r.forward_pass, 2475);
        assert_eq!(r.total - r.reverse_pass, 2475);
    }
    #[test]
    fn doctor_patch_passes() {
        assert!(run_oracle(|x| x * 100 / 2500).ok());
    }
    #[test]
    fn diag_vectors_agree_with_oracle() {
        for (x, want, _bug) in [(0, 0, 0), (25, 1, 0), (1250, 50, 0), (2499, 99, 0), (2500, 100, 100)] {
            assert_eq!(oracle(x), want);
        }
        assert_eq!(Bank::A.other(), Bank::B);
    }
}
