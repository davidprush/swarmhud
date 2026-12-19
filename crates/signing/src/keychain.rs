//! macOS Keychain key store (generic password items) through the Security framework item API:
//! SecItemAdd, SecItemUpdate, SecItemCopyMatching and SecItemDelete (security-framework crate). Secrets are passed
//! in memory as CFData; no process is spawned and no key byte is ever placed in a command line.
//!
//! Two targets:
//! - [KeychainStore::user_default]: the user's keychain search list, for the real app only. It panics in this crate's
//!   unit tests.
//! - [KeychainStore::isolated]: one explicit keychain file named on every call (kSecUseKeychain / kSecMatchSearchList).
//!   It refuses the login and system keychains and anything under Library/Keychains.
//!
//! The item operations sit behind [KeychainBackend], so tests drive the store through a recording in-memory backend
//! and never reach a real keychain.
//!
//! [TempKeychain] creates a throwaway keychain file (SecKeychainCreate, random password, in memory) and removes it on
//! drop with "security delete-keychain `<path>`", whose only argument is the path. Creating a keychain may add it to
//! the user's keychain search list until it is deleted, so it is only used by an opt-in test.

use crate::keys::{os_random, KeyError, KeyItem, KeyStore};
use crate::sha::hex;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The security tool, used only to delete a [TempKeychain] (argument: the keychain path).
pub const SECURITY: &str = "/usr/bin/security";
/// errSecItemNotFound.
pub const ERR_ITEM_NOT_FOUND: i32 = -25300;
/// errSecDuplicateItem.
pub const ERR_DUPLICATE_ITEM: i32 = -25299;

/// Which keychain every call names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeychainTarget {
    /// The user's default search list (production only).
    UserDefault,
    /// One explicit keychain file.
    File(PathBuf),
}

/// Result of an add.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddOutcome {
    /// New item.
    Added,
    /// An item with this service and account already exists (errSecDuplicateItem).
    Duplicate,
}

/// The four Keychain item operations, one call each.
pub trait KeychainBackend: Send {
    /// SecItemCopyMatching (class generic password, service, account, return data). None when absent.
    fn copy(&self, target: &KeychainTarget, item: &KeyItem) -> Result<Option<Vec<u8>>, KeyError>;
    /// SecItemAdd.
    fn add(&mut self, target: &KeychainTarget, item: &KeyItem, secret: &[u8]) -> Result<AddOutcome, KeyError>;
    /// SecItemUpdate (value data only).
    fn update(&mut self, target: &KeychainTarget, item: &KeyItem, secret: &[u8]) -> Result<(), KeyError>;
    /// SecItemDelete. False when absent.
    fn delete(&mut self, target: &KeychainTarget, item: &KeyItem) -> Result<bool, KeyError>;
}

/// Keychain-backed [KeyStore].
pub struct KeychainStore { target: KeychainTarget, backend: Box<dyn KeychainBackend> }

impl std::fmt::Debug for KeychainStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.debug_struct("KeychainStore").field("target", &self.target).finish_non_exhaustive() }
}

/// True for a path that is, or may be, a login keychain or any keychain in a user's Library/Keychains folder.
pub fn is_protected_keychain(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let text = path.to_string_lossy().to_ascii_lowercase();
    name.starts_with("login.keychain") || name.starts_with("system.keychain") || text.contains("/library/keychains") || text.contains("~/")
}

/// The platform backend: Security framework on macOS, a refusing stub elsewhere.
pub fn platform_backend() -> Box<dyn KeychainBackend> {
    #[cfg(target_os = "macos")]
    { Box::new(secitem::SecItemBackend) }
    #[cfg(not(target_os = "macos"))]
    { Box::new(Unsupported) }
}

/// Backend for platforms without a Keychain: every call fails.
#[derive(Clone, Copy, Debug, Default)]
pub struct Unsupported;

impl KeychainBackend for Unsupported {
    fn copy(&self, _: &KeychainTarget, _: &KeyItem) -> Result<Option<Vec<u8>>, KeyError> { Err(KeyError::Store("no Keychain on this platform".into())) }
    fn add(&mut self, _: &KeychainTarget, _: &KeyItem, _: &[u8]) -> Result<AddOutcome, KeyError> { Err(KeyError::Store("no Keychain on this platform".into())) }
    fn update(&mut self, _: &KeychainTarget, _: &KeyItem, _: &[u8]) -> Result<(), KeyError> { Err(KeyError::Store("no Keychain on this platform".into())) }
    fn delete(&mut self, _: &KeychainTarget, _: &KeyItem) -> Result<bool, KeyError> { Err(KeyError::Store("no Keychain on this platform".into())) }
}

impl KeychainStore {
    /// The user's keychain search list. For the running app only; panics in unit tests of this crate.
    pub fn user_default() -> KeychainStore {
        if cfg!(test) {
            panic!("tests must not use the user's keychain");
        }
        KeychainStore { target: KeychainTarget::UserDefault, backend: platform_backend() }
    }

    /// One explicit keychain file (absolute path ending in .keychain or .keychain-db, not a login keychain).
    pub fn isolated(path: impl Into<PathBuf>) -> Result<KeychainStore, KeyError> {
        let path = path.into();
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if !path.is_absolute() { return Err(KeyError::Refused("keychain path must be absolute".into())); }
        if !(name.ends_with(".keychain-db") || name.ends_with(".keychain")) { return Err(KeyError::Refused("not a .keychain-db file".into())); }
        if is_protected_keychain(&path) { return Err(KeyError::Refused(format!("protected keychain {}", path.display()))); }
        Ok(KeychainStore { target: KeychainTarget::File(path), backend: platform_backend() })
    }

    /// Replace the item backend (tests use a recording in-memory backend).
    pub fn with_backend(mut self, backend: Box<dyn KeychainBackend>) -> KeychainStore { self.backend = backend; self }

    /// The target keychain.
    pub fn target(&self) -> &KeychainTarget { &self.target }
}

impl KeyStore for KeychainStore {
    fn load(&self, item: &KeyItem) -> Result<Option<Vec<u8>>, KeyError> { self.backend.copy(&self.target, item) }

    fn store(&mut self, item: &KeyItem, secret: &[u8]) -> Result<(), KeyError> {
        match self.backend.add(&self.target, item, secret)? {
            AddOutcome::Added => Ok(()),
            AddOutcome::Duplicate => self.backend.update(&self.target, item, secret),
        }
    }

    fn remove(&mut self, item: &KeyItem) -> Result<bool, KeyError> { self.backend.delete(&self.target, item) }
}

#[cfg(target_os = "macos")]
mod secitem {
    //! SecItem* calls through security-framework.
    use super::{AddOutcome, KeychainBackend, KeychainTarget, ERR_DUPLICATE_ITEM, ERR_ITEM_NOT_FOUND};
    use crate::keys::{KeyError, KeyItem};
    use core_foundation::data::CFData;
    use security_framework::item::{update_item, ItemAddOptions, ItemAddValue, ItemClass, ItemSearchOptions, ItemUpdateOptions, ItemUpdateValue, Limit, Location, SearchResult};
    use security_framework::os::macos::keychain::SecKeychain;

    /// Security framework backend.
    pub struct SecItemBackend;

    fn err(op: &str, e: security_framework::base::Error) -> KeyError { KeyError::Store(format!("{op} failed: OSStatus {}", e.code())) }

    fn keychain(target: &KeychainTarget) -> Result<Option<SecKeychain>, KeyError> {
        match target {
            KeychainTarget::UserDefault => Ok(None),
            KeychainTarget::File(p) => SecKeychain::open(p).map(Some).map_err(|e| err("SecKeychainOpen", e)),
        }
    }

    fn search(target: &KeychainTarget, item: &KeyItem) -> Result<ItemSearchOptions, KeyError> {
        let mut o = ItemSearchOptions::new();
        o.class(ItemClass::generic_password()).service(&item.service).account(&item.account);
        if let Some(kc) = keychain(target)? { o.keychains(&[kc]); }
        Ok(o)
    }

    impl KeychainBackend for SecItemBackend {
        fn copy(&self, target: &KeychainTarget, item: &KeyItem) -> Result<Option<Vec<u8>>, KeyError> {
            let mut o = search(target, item)?;
            o.load_data(true).limit(Limit::Max(1));
            match o.search() {
                Ok(found) => Ok(found.into_iter().find_map(|r| if let SearchResult::Data(d) = r { Some(d) } else { None })),
                Err(e) if e.code() == ERR_ITEM_NOT_FOUND => Ok(None),
                Err(e) => Err(err("SecItemCopyMatching", e)),
            }
        }

        fn add(&mut self, target: &KeychainTarget, item: &KeyItem, secret: &[u8]) -> Result<AddOutcome, KeyError> {
            let mut o = ItemAddOptions::new(ItemAddValue::Data { class: ItemClass::generic_password(), data: CFData::from_buffer(secret) });
            o.set_service(&item.service).set_account_name(&item.account).set_label(&item.service);
            match keychain(target)? {
                Some(kc) => { o.set_location(Location::FileKeychain(kc)); }
                None => { o.set_location(Location::DefaultFileKeychain); }
            }
            match o.add() {
                Ok(()) => Ok(AddOutcome::Added),
                Err(e) if e.code() == ERR_DUPLICATE_ITEM => Ok(AddOutcome::Duplicate),
                Err(e) => Err(err("SecItemAdd", e)),
            }
        }

        fn update(&mut self, target: &KeychainTarget, item: &KeyItem, secret: &[u8]) -> Result<(), KeyError> {
            let mut u = ItemUpdateOptions::new();
            u.set_value(ItemUpdateValue::Data(CFData::from_buffer(secret)));
            update_item(&search(target, item)?, &u).map_err(|e| err("SecItemUpdate", e))
        }

        fn delete(&mut self, target: &KeychainTarget, item: &KeyItem) -> Result<bool, KeyError> {
            match search(target, item)?.delete() {
                Ok(()) => Ok(true),
                Err(e) if e.code() == ERR_ITEM_NOT_FOUND => Ok(false),
                Err(e) => Err(err("SecItemDelete", e)),
            }
        }
    }
}

/// One recorded backend call (tests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendCall {
    /// "copy", "add", "update" or "delete".
    pub op: &'static str,
    /// Target named by the call.
    pub target: KeychainTarget,
    /// Item service.
    pub service: String,
    /// Item account.
    pub account: String,
}

/// In-memory backend that records every call (for tests; never touches a keychain).
#[derive(Default)]
pub struct RecordingBackend {
    items: std::collections::BTreeMap<(String, String, String), Vec<u8>>,
    /// Calls so far, shared with the test.
    pub calls: std::sync::Arc<Mutex<Vec<BackendCall>>>,
}

impl RecordingBackend {
    fn key(target: &KeychainTarget, item: &KeyItem) -> (String, String, String) {
        (format!("{target:?}"), item.service.clone(), item.account.clone())
    }
    fn log(&self, op: &'static str, target: &KeychainTarget, item: &KeyItem) {
        if let Ok(mut c) = self.calls.lock() { c.push(BackendCall { op, target: target.clone(), service: item.service.clone(), account: item.account.clone() }); }
    }
}

impl KeychainBackend for RecordingBackend {
    fn copy(&self, t: &KeychainTarget, i: &KeyItem) -> Result<Option<Vec<u8>>, KeyError> { self.log("copy", t, i); Ok(self.items.get(&Self::key(t, i)).cloned()) }
    fn add(&mut self, t: &KeychainTarget, i: &KeyItem, s: &[u8]) -> Result<AddOutcome, KeyError> {
        self.log("add", t, i);
        let k = Self::key(t, i);
        if self.items.contains_key(&k) { return Ok(AddOutcome::Duplicate); }
        self.items.insert(k, s.to_vec());
        Ok(AddOutcome::Added)
    }
    fn update(&mut self, t: &KeychainTarget, i: &KeyItem, s: &[u8]) -> Result<(), KeyError> {
        self.log("update", t, i);
        match self.items.get_mut(&Self::key(t, i)) { Some(v) => { *v = s.to_vec(); Ok(()) } None => Err(KeyError::Store("update of a missing item".into())) }
    }
    fn delete(&mut self, t: &KeychainTarget, i: &KeyItem) -> Result<bool, KeyError> { self.log("delete", t, i); Ok(self.items.remove(&Self::key(t, i)).is_some()) }
}

static SPAWNED: Mutex<Vec<Vec<OsString>>> = Mutex::new(Vec::new());

/// The only place this crate starts a process. Every argv is recorded (see [spawned_argv]).
fn run_tool(tool: &Path, args: &[OsString]) -> bool {
    let mut argv = vec![tool.as_os_str().to_os_string()];
    argv.extend(args.iter().cloned());
    if let Ok(mut s) = SPAWNED.lock() { s.push(argv); }
    std::process::Command::new(tool).args(args).output().map(|o| o.status.success()).unwrap_or(false)
}

/// Every argv this crate has spawned in this process, oldest first.
pub fn spawned_argv() -> Vec<Vec<OsString>> { SPAWNED.lock().map(|s| s.clone()).unwrap_or_default() }

/// The argv used to delete a temporary keychain: the path only.
pub fn delete_keychain_args(path: &Path) -> Vec<OsString> { vec![OsString::from("delete-keychain"), path.as_os_str().to_os_string()] }

/// A temporary keychain file in its own directory, deleted on drop.
pub struct TempKeychain { dir: PathBuf, path: PathBuf }

impl TempKeychain {
    /// Create `parent/swarmhud-kc-<random>/test.keychain-db` with a random in-memory password (SecKeychainCreate).
    #[cfg(target_os = "macos")]
    pub fn create(parent: &Path) -> Result<TempKeychain, KeyError> {
        use security_framework::os::macos::keychain::{CreateOptions, KeychainSettings};
        let mut r = [0u8; 24];
        os_random(&mut r).map_err(|e| KeyError::Store(e.to_string()))?;
        let dir = parent.join(format!("swarmhud-kc-{}", hex(&r[..6])));
        let path = dir.join("test.keychain-db");
        if is_protected_keychain(&path) { return Err(KeyError::Refused(path.display().to_string())); }
        std::fs::create_dir_all(&dir).map_err(|e| KeyError::Store(e.to_string()))?;
        let tk = TempKeychain { dir, path };
        let pw = hex(&r[6..]);
        let mut kc = CreateOptions::new().password(&pw).prompt_user(false).create(&tk.path).map_err(|e| KeyError::Store(format!("SecKeychainCreate: {}", e.code())))?;
        kc.unlock(Some(&pw)).map_err(|e| KeyError::Store(format!("SecKeychainUnlock: {}", e.code())))?;
        let mut s = KeychainSettings::new();
        s.set_lock_interval(None);
        s.set_lock_on_sleep(false);
        kc.set_settings(&s).map_err(|e| KeyError::Store(format!("SecKeychainSetSettings: {}", e.code())))?;
        Ok(tk)
    }
    /// Not available without a Keychain.
    #[cfg(not(target_os = "macos"))]
    pub fn create(_parent: &Path) -> Result<TempKeychain, KeyError> {
        let _ = (os_random, hex);
        Err(KeyError::Store("no Keychain on this platform".into()))
    }
    /// Keychain file path.
    pub fn path(&self) -> &Path { &self.path }
    /// A store bound to this file.
    pub fn store(&self) -> Result<KeychainStore, KeyError> { KeychainStore::isolated(self.path.clone()) }
}

impl Drop for TempKeychain {
    fn drop(&mut self) {
        let _ = run_tool(Path::new(SECURITY), &delete_keychain_args(&self.path));
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
