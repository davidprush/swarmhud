//! S10 pass 5c: local-only P-256 ECIES sealing of the 32-byte fleet key (Security.framework only, no new crates).
//! Algorithm: kSecKeyAlgorithmECIESEncryptionCofactorVariableIVX963SHA256AESGCM (SecKeyCreateEncryptedData /
//! SecKeyCreateDecryptedData). Keys are created in memory (not permanent); swarmhud-s10-net keeps the private wrap key as
//! a Keychain item (default access list) only between the Prepare and Finish steps on AirHub / AirClient.
//! Blob format: b"S10K" || ECIES output (65-byte ephemeral public key || AES-GCM ciphertext || 16-byte tag).

/// Length of an uncompressed P-256 public key (0x04 || X || Y).
pub const PUB_LEN: usize = 65;
/// Length of a P-256 private key in Security.framework's external representation (0x04 || X || Y || D).
pub const PRIV_LEN: usize = 97;
/// Sealed-blob magic.
pub const MAGIC: &[u8; 4] = b"S10K";

#[cfg(target_os = "macos")]
mod mac {
    use super::{MAGIC, PRIV_LEN, PUB_LEN};
    use core_foundation::base::TCFType;
    use core_foundation::data::CFData;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::error::CFError;
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;
    use security_framework::key::{Algorithm, GenerateKeyOptions, KeyType, SecKey};
    use security_framework_sys::item::{kSecAttrKeyClass, kSecAttrKeyClassPrivate, kSecAttrKeyClassPublic, kSecAttrKeySizeInBits, kSecAttrKeyType, kSecAttrKeyTypeECSECPrimeRandom};
    use security_framework_sys::key::SecKeyCreateWithData;

    const ALG: Algorithm = Algorithm::ECIESEncryptionCofactorVariableIVX963SHA256AESGCM;

    /// New in-memory P-256 key pair: (private external representation, public key).
    pub fn wrap_keypair() -> Result<(Vec<u8>, Vec<u8>), String> {
        let mut o = GenerateKeyOptions::default();
        o.set_key_type(KeyType::ec_sec_prime_random()).set_size_in_bits(256);
        let k = SecKey::new(&o).map_err(|e| format!("SecKeyCreateRandomKey failed: {e}"))?;
        let p = k.external_representation().ok_or("SecKeyCopyExternalRepresentation failed")?.to_vec();
        let q = public_of_key(&k)?;
        if p.len() != PRIV_LEN { return Err("unexpected P-256 private key length".into()); }
        Ok((p, q))
    }
    fn public_of_key(k: &SecKey) -> Result<Vec<u8>, String> {
        let q = k.public_key().and_then(|q| q.external_representation()).ok_or("SecKeyCopyPublicKey failed")?.to_vec();
        if q.len() != PUB_LEN || q[0] != 4 { return Err("unexpected P-256 public key".into()); }
        Ok(q)
    }
    fn import(bytes: &[u8], private: bool) -> Result<SecKey, String> {
        // SAFETY: the constants are static CFStrings exported by Security.framework.
        let (kt, ktv, kc, kcv, ks) = unsafe {
            (CFString::wrap_under_get_rule(kSecAttrKeyType), CFString::wrap_under_get_rule(kSecAttrKeyTypeECSECPrimeRandom), CFString::wrap_under_get_rule(kSecAttrKeyClass),
             CFString::wrap_under_get_rule(if private { kSecAttrKeyClassPrivate } else { kSecAttrKeyClassPublic }), CFString::wrap_under_get_rule(kSecAttrKeySizeInBits))
        };
        let d = CFDictionary::from_CFType_pairs(&[(kt, ktv.as_CFType()), (kc, kcv.as_CFType()), (ks, CFNumber::from(256).as_CFType())]);
        let data = CFData::from_buffer(bytes);
        let mut err = std::ptr::null_mut();
        // SAFETY: valid CFData / CFDictionary refs; the result follows the create rule.
        let r = unsafe { SecKeyCreateWithData(data.as_concrete_TypeRef(), d.as_concrete_TypeRef(), &mut err) };
        if r.is_null() {
            let why = if err.is_null() { "unknown".to_string() } else { unsafe { CFError::wrap_under_create_rule(err) }.description().to_string() };
            return Err(format!("not a valid P-256 {} key ({why})", if private { "private" } else { "public" }));
        }
        Ok(unsafe { SecKey::wrap_under_create_rule(r) })
    }
    /// Public key of a stored private wrap key.
    pub fn public_of(private: &[u8]) -> Result<Vec<u8>, String> { public_of_key(&import(private, true)?) }
    /// Seal plaintext to a P-256 public key.
    pub fn seal(public: &[u8], plain: &[u8]) -> Result<Vec<u8>, String> {
        if public.len() != PUB_LEN || public[0] != 4 { return Err("not a P-256 public key".into()); }
        let k = import(public, false)?;
        let ct = k.encrypt_data(ALG, plain).map_err(|e| format!("SecKeyCreateEncryptedData failed: {e}"))?;
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&ct);
        Ok(out)
    }
    /// Open a sealed blob with the private wrap key (AES-GCM: any tampering fails).
    pub fn unseal(private: &[u8], blob: &[u8]) -> Result<Vec<u8>, String> {
        let ct = blob.strip_prefix(&MAGIC[..]).ok_or("not a SwarmHUD sealed key (bad header)")?;
        let k = import(private, true)?;
        k.decrypt_data(ALG, ct).map_err(|_| "the sealed key does not open with this Mac's wrap key (tampered, corrupt, or sealed for another Mac)".to_string())
    }
}
#[cfg(target_os = "macos")]
pub use mac::{public_of, seal, unseal, wrap_keypair};

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    #[test]
    fn ecies_round_trip_tamper_and_wrong_key() {
        let (p, q) = wrap_keypair().unwrap();
        assert_eq!(public_of(&p).unwrap(), q);
        let key = [7u8; 32];
        let b = seal(&q, &key).unwrap();
        assert_eq!(&b[..4], MAGIC);
        assert!(!b.windows(32).any(|w| w == key), "plaintext must not appear in the blob");
        assert_eq!(unseal(&p, &b).unwrap(), key.to_vec());
        let b2 = seal(&q, &key).unwrap();
        assert_ne!(b, b2, "fresh ephemeral key per seal");
        for i in [4usize, 40, 70, b.len() - 1] { let mut t = b.clone(); t[i] ^= 1; assert!(unseal(&p, &t).is_err(), "tamper at {i}"); }
        assert!(unseal(&p, &b[..b.len() - 1]).is_err());
        let (p2, _) = wrap_keypair().unwrap();
        assert!(unseal(&p2, &b).is_err(), "wrong key must fail");
        assert!(seal(&[1u8; 65], &key).is_err());
        assert!(seal(&q[..64], &key).is_err());
    }
}
