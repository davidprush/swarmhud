//! Swarm key material and where it is kept.
//!
//! One swarm has a 16-byte run id, a 32-byte beacon key shared by all nodes (swarm_ci.py Lab.key) and one 32-byte
//! key per unordered node pair for SWM1-Q/R (Lab.keys[(a, b)], a < b). Each secret is one store item:
//! service "`org.swarmhud.swarm.<swarm id>`", accounts "run", "beacon", "pair-1-2", "pair-1-3", "pair-2-3".
//! Values are stored as lowercase hex text.

use crate::sha::{hex, unhex};
use std::collections::BTreeMap;
use std::fmt;

/// Service name prefix for store items.
pub const SERVICE_PREFIX: &str = "org.swarmhud.swarm";

/// Keys of one swarm.
#[derive(Clone, PartialEq, Eq)]
pub struct SwarmKeys {
    /// Run id carried in beacons and SWM1-Q.
    pub run: [u8; 16],
    /// Beacon key (SWM1-B).
    pub beacon: [u8; 32],
    /// Pair keys for (1,2), (1,3), (2,3).
    pub pairs: [[u8; 32]; 3],
}

impl fmt::Debug for SwarmKeys {
    // Never print key material.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("SwarmKeys { .. }") }
}

/// Index of the unordered pair (a, b) of nodes 1..=3, a != b.
pub fn pair_index(a: u8, b: u8) -> Option<usize> {
    match (a.min(b), a.max(b)) { (1, 2) => Some(0), (1, 3) => Some(1), (2, 3) => Some(2), _ => None }
}

impl SwarmKeys {
    /// Key for traffic between a and b.
    pub fn pair(&self, a: u8, b: u8) -> Option<&[u8; 32]> { pair_index(a, b).map(|i| &self.pairs[i]) }

    /// Fresh random keys from the OS generator (/dev/urandom).
    pub fn generate() -> std::io::Result<SwarmKeys> {
        let mut r = [0u8; 16 + 32 * 4];
        os_random(&mut r)?;
        let mut k = SwarmKeys { run: [0; 16], beacon: [0; 32], pairs: [[0; 32]; 3] };
        k.run.copy_from_slice(&r[..16]);
        k.beacon.copy_from_slice(&r[16..48]);
        for i in 0..3 { k.pairs[i].copy_from_slice(&r[48 + 32 * i..80 + 32 * i]); }
        Ok(k)
    }
}

/// Fill buf from /dev/urandom.
pub fn os_random(buf: &mut [u8]) -> std::io::Result<()> {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")?.read_exact(buf)
}

/// One stored secret.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct KeyItem {
    /// Keychain service.
    pub service: String,
    /// Keychain account.
    pub account: String,
}

impl KeyItem {
    /// Item of swarm id with account name.
    pub fn new(swarm: u32, account: &str) -> KeyItem { KeyItem { service: format!("{SERVICE_PREFIX}.{swarm}"), account: account.to_string() } }
}

/// Key store errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyError {
    /// A required item is missing.
    Missing(String),
    /// Stored value is not hex of the right length.
    Corrupt(String),
    /// The store refused or failed (message has no secret).
    Store(String),
    /// The keychain path is not allowed for this store (for example the login keychain).
    Refused(String),
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for KeyError {}

/// Where swarm secrets live. Production: [crate::keychain::KeychainStore]. Tests: [MemoryKeyStore] or an
/// isolated temporary keychain file, never the login keychain.
pub trait KeyStore {
    /// Read a secret, None if absent.
    fn load(&self, item: &KeyItem) -> Result<Option<Vec<u8>>, KeyError>;
    /// Create or replace a secret.
    fn store(&mut self, item: &KeyItem, secret: &[u8]) -> Result<(), KeyError>;
    /// Delete a secret; false if it was absent.
    fn remove(&mut self, item: &KeyItem) -> Result<bool, KeyError>;
}

/// In-memory store (tests and the simulation).
#[derive(Default)]
pub struct MemoryKeyStore { items: BTreeMap<KeyItem, Vec<u8>> }

impl MemoryKeyStore {
    /// Number of items.
    pub fn len(&self) -> usize { self.items.len() }
    /// No items.
    pub fn is_empty(&self) -> bool { self.items.is_empty() }
}

impl KeyStore for MemoryKeyStore {
    fn load(&self, item: &KeyItem) -> Result<Option<Vec<u8>>, KeyError> { Ok(self.items.get(item).cloned()) }
    fn store(&mut self, item: &KeyItem, secret: &[u8]) -> Result<(), KeyError> { self.items.insert(item.clone(), secret.to_vec()); Ok(()) }
    fn remove(&mut self, item: &KeyItem) -> Result<bool, KeyError> { Ok(self.items.remove(item).is_some()) }
}

const ACCOUNTS: [&str; 5] = ["run", "beacon", "pair-1-2", "pair-1-3", "pair-2-3"];

/// Write all five items of a swarm (hex text).
pub fn provision(store: &mut dyn KeyStore, swarm: u32, k: &SwarmKeys) -> Result<(), KeyError> {
    let values: [&[u8]; 5] = [&k.run, &k.beacon, &k.pairs[0], &k.pairs[1], &k.pairs[2]];
    for (a, v) in ACCOUNTS.iter().zip(values) { store.store(&KeyItem::new(swarm, a), hex(v).as_bytes())?; }
    Ok(())
}

/// Read all five items of a swarm.
pub fn load_keys(store: &dyn KeyStore, swarm: u32) -> Result<SwarmKeys, KeyError> {
    let get = |a: &str, n: usize| -> Result<Vec<u8>, KeyError> {
        let raw = store.load(&KeyItem::new(swarm, a))?.ok_or_else(|| KeyError::Missing(a.to_string()))?;
        let text = String::from_utf8(raw).map_err(|_| KeyError::Corrupt(a.to_string()))?;
        unhex(&text, n).ok_or_else(|| KeyError::Corrupt(a.to_string()))
    };
    let mut k = SwarmKeys { run: [0; 16], beacon: [0; 32], pairs: [[0; 32]; 3] };
    k.run.copy_from_slice(&get("run", 16)?);
    k.beacon.copy_from_slice(&get("beacon", 32)?);
    for (i, a) in ACCOUNTS[2..].iter().enumerate() { k.pairs[i].copy_from_slice(&get(a, 32)?); }
    Ok(k)
}

/// Delete all five items of a swarm; returns how many existed.
pub fn forget(store: &mut dyn KeyStore, swarm: u32) -> Result<usize, KeyError> {
    let mut n = 0;
    for a in ACCOUNTS { if store.remove(&KeyItem::new(swarm, a))? { n += 1; } }
    Ok(n)
}
