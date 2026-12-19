//! SwarmHUD signed messaging: HMAC-SHA256 over the SWM1 wire forms, replay protection and per-swarm keys.
//!
//! Ported from llm.asm baremetal-swarm (MIT): 00-engine/baremetal/swarm/{hmac,beacon,http,messages}.inc.
//! - [sha]: SHA-256 / HMAC-SHA256 (RFC 4231 checked), constant-time compare, hex.
//! - [keys]: [keys::SwarmKeys], the [keys::KeyStore] trait, [keys::MemoryKeyStore].
//! - [keychain]: macOS Keychain store (user default for the app; isolated file for tests), temporary keychain.
//! - [guard]: beacon replay guard, request counter admission, message id ledger.
//! - [swm1]: signing and verification of SWM1-B / SWM1-Q / SWM1-R.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod guard;
pub mod keychain;
pub mod keys;
pub mod sha;
pub mod swm1;

use std::fmt;
pub use keys::{KeyError, KeyItem, KeyStore, MemoryKeyStore, SwarmKeys};
pub use swarmhud_proto::{headers, SwarmMsg};
pub use swm1::Swm1;

/// A signed frame as it travels over HTTP (app-level view).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Value of the X-Swarm header (src/dst/boot ids/counter).
    pub x_swarm: String,
    /// Authorization / X-Swarm-Auth tag text.
    pub auth_hex: String,
    /// Canonical JSON body.
    pub body: Vec<u8>,
}

/// Reasons a frame is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reject {
    /// MAC mismatch.
    BadMac,
    /// Counter or message id already seen.
    Replay,
    /// Sender role not allowed on this route.
    WrongRole,
    /// Body over the size limit.
    Oversize,
    /// Body or header malformed.
    Malformed,
    /// No key for this pair.
    NoKey,
    /// Not implemented in this stage.
    Unimplemented,
}

impl fmt::Display for Reject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for Reject {}

/// Signs outgoing messages and verifies incoming frames (the app's hook; the swarm link uses [Swm1] directly).
pub trait Signer {
    /// Produce a signed frame for a message.
    fn sign(&mut self, msg: &SwarmMsg) -> Result<Frame, Reject>;
    /// Verify a frame and return the message, or why it was refused.
    fn verify(&mut self, frame: &Frame) -> Result<SwarmMsg, Reject>;
}

/// Stub used by the app until it joins a live swarm (S5): refuses everything.
#[derive(Debug, Default)]
pub struct UnimplementedSigner;

impl Signer for UnimplementedSigner {
    fn sign(&mut self, _msg: &SwarmMsg) -> Result<Frame, Reject> { Err(Reject::Unimplemented) }
    fn verify(&mut self, _frame: &Frame) -> Result<SwarmMsg, Reject> { Err(Reject::Unimplemented) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swarmhud_proto::Kind;
    #[test]
    fn stub_refuses() {
        let mut s = UnimplementedSigner;
        let m = SwarmMsg { from: 1, to: 3, id: 1, reply_to: 0, incident: 0, kind: Kind::Note, hops: 0, text: vec![] };
        assert_eq!(s.sign(&m), Err(Reject::Unimplemented));
        assert_eq!(headers::X_SWARM_AUTH, "X-Swarm-Auth");
    }

    #[test]
    #[should_panic(expected = "tests must not use the user's keychain")]
    fn user_keychain_store_refuses_to_exist_in_tests() { let _ = keychain::KeychainStore::user_default(); }
}
