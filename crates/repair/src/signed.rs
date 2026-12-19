//! Signed modules: HMAC-SHA256 under the swarm repair key plus a SHA-256 witness, checked before compiling.
//!
//! repair key = HMAC-SHA256(beacon key of the swarm, "SWHUD-REPAIR-KEY-1"); the beacon key comes from the swarm
//! Keychain item via swarmhud-signing (tests use an isolated MemoryKeyStore).
//! mac = HMAC-SHA256(repair key, "SWHUD-REPAIR-1" || u32le(len) || wasm || witness), witness = SHA-256(wasm).

use crate::sandbox::{check_shape, MAX_MODULE_BYTES};
use crate::RepairError;
use swarmhud_signing::keys::{load_keys, KeyError, KeyStore, SwarmKeys};
use swarmhud_signing::sha::{ct_eq, hex, hmac_sha256, sha256};

/// Domain prefix of the module MAC.
pub const DOMAIN: &[u8] = b"SWHUD-REPAIR-1";
/// Label deriving the repair key from the beacon key.
pub const KEY_LABEL: &[u8] = b"SWHUD-REPAIR-KEY-1";

/// The repair key of a swarm.
pub fn repair_key(k: &SwarmKeys) -> [u8; 32] { hmac_sha256(&k.beacon, KEY_LABEL) }

/// Load the swarm keys from a store and derive the repair key.
pub fn load_repair_key(store: &dyn KeyStore, swarm: u32) -> Result<[u8; 32], KeyError> { Ok(repair_key(&load_keys(store, swarm)?)) }

/// A module with its witness and MAC.
#[derive(Clone, PartialEq, Eq)]
pub struct SignedModule {
    /// Binary wasm.
    pub wasm: Vec<u8>,
    /// SHA-256 of wasm, as claimed by the signer.
    pub witness: [u8; 32],
    /// MAC over domain, length, wasm and witness (all zero = unsigned).
    pub mac: [u8; 32],
}

impl std::fmt::Debug for SignedModule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SignedModule {{ {} bytes, witness {}.., mac {}.. }}", self.wasm.len(), &hex(&self.witness)[..8], &hex(&self.mac)[..8])
    }
}

fn mac(key: &[u8; 32], wasm: &[u8], witness: &[u8; 32]) -> [u8; 32] {
    let mut m = Vec::with_capacity(DOMAIN.len() + 4 + wasm.len() + 32);
    m.extend_from_slice(DOMAIN);
    m.extend_from_slice(&(wasm.len() as u32).to_le_bytes());
    m.extend_from_slice(wasm);
    m.extend_from_slice(witness);
    hmac_sha256(key, &m)
}

impl SignedModule {
    /// Sign a module (witness computed here).
    pub fn sign(key: &[u8; 32], wasm: Vec<u8>) -> SignedModule {
        let witness = sha256(&wasm);
        SignedModule::sign_with_witness(key, wasm, witness)
    }
    /// Sign with a signer-supplied witness (a wrong one is refused by [SignedModule::verify]).
    pub fn sign_with_witness(key: &[u8; 32], wasm: Vec<u8>, witness: [u8; 32]) -> SignedModule {
        let mac = mac(key, &wasm, &witness);
        SignedModule { wasm, witness, mac }
    }
    /// An unsigned module (MAC all zero).
    pub fn unsigned(wasm: Vec<u8>) -> SignedModule { SignedModule { witness: sha256(&wasm), wasm, mac: [0; 32] } }
    /// Size cap, signature, witness and header, in that order; nothing is compiled.
    pub fn verify(&self, key: &[u8; 32]) -> Result<(), RepairError> {
        if self.wasm.len() > MAX_MODULE_BYTES { return Err(RepairError::Oversized { len: self.wasm.len(), max: MAX_MODULE_BYTES }); }
        if self.mac == [0; 32] { return Err(RepairError::Unsigned); }
        if !ct_eq(&self.mac, &mac(key, &self.wasm, &self.witness)) { return Err(RepairError::BadMac); }
        if !ct_eq(&self.witness, &sha256(&self.wasm)) { return Err(RepairError::WitnessMismatch); }
        check_shape(&self.wasm)
    }
    /// S8d: the checks the HUD can make without the key: size cap, a non-zero MAC, witness and header.
    pub fn verify_unkeyed(&self) -> Result<(), RepairError> {
        if self.wasm.len() > MAX_MODULE_BYTES { return Err(RepairError::Oversized { len: self.wasm.len(), max: MAX_MODULE_BYTES }); }
        if self.mac == [0; 32] { return Err(RepairError::Unsigned); }
        if !ct_eq(&self.witness, &sha256(&self.wasm)) { return Err(RepairError::WitnessMismatch); }
        check_shape(&self.wasm)
    }
    /// CRC-32 of the module bytes (the bank CRC shown by the HUD).
    pub fn crc32(&self) -> u32 { crate::crc32::crc32(&self.wasm) }
}
