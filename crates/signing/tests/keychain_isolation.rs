//! Keychain isolation (S4 hard rule, S5 hardening): tests never read, write, modify or delete an item in a real
//! keychain, and no key byte ever appears in the argv of a process spawned by this crate.
//!
//! - The production store (user default search list) cannot be built in tests (unit test in lib.rs).
//! - The isolated store refuses login/system keychains and anything under Library/Keychains.
//! - A recording in-memory backend proves that every SecItem call names the isolated keychain file.
//! - The crate starts processes in one place only (keychain::run_tool, used to delete a temporary keychain by path);
//!   every argv it spawned is recorded and checked for key material, and the sources are scanned for other spawns.
//! - On macOS, the login keychain file's metadata (size, mtime; contents are never opened) and the user's keychain
//!   search list are identical before and after.
//! - With SWARMHUD_TEMP_KEYCHAIN=1, a real temporary keychain round trip runs (off by default: creating a keychain may
//!   edit the user's keychain search list outside the project).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use swarmhud_signing::keychain::{delete_keychain_args, is_protected_keychain, spawned_argv, BackendCall, KeychainStore, KeychainTarget, RecordingBackend, TempKeychain};
use swarmhud_signing::keys::{forget, load_keys, provision, KeyError, KeyItem, KeyStore, MemoryKeyStore, SwarmKeys};
use swarmhud_signing::sha::hex;

fn tmp(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn keys() -> SwarmKeys {
    SwarmKeys { run: [3; 16], beacon: [4; 32], pairs: [[5; 32], [6; 32], [7; 32]] }
}

fn login_keychain_meta() -> Option<(u64, std::time::SystemTime)> {
    let home = std::env::var_os("HOME")?;
    let m = std::fs::metadata(Path::new(&home).join("Library/Keychains/login.keychain-db")).ok()?;
    Some((m.len(), m.modified().ok()?))
}

fn search_list() -> Option<String> {
    let o = std::process::Command::new("/usr/bin/security").args(["list-keychains", "-d", "user"]).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).to_string())
}

#[test]
fn isolated_store_refuses_login_and_library_keychains() {
    for p in ["/Users/grokbot/Library/Keychains/login.keychain-db", "/tmp/x/login.keychain-db", "/tmp/x/login.keychain",
              "/Library/Keychains/System.keychain", "/Users/x/Library/Keychains/other.keychain-db", "/tmp/x/System.keychain-db"] {
        assert!(matches!(KeychainStore::isolated(p), Err(KeyError::Refused(_))), "{p}");
        assert!(is_protected_keychain(Path::new(p)), "{p}");
    }
    assert!(KeychainStore::isolated("relative.keychain-db").is_err());
    assert!(KeychainStore::isolated("/tmp/x/keys.txt").is_err());
    let ok = KeychainStore::isolated("/tmp/x/swarmhud-test.keychain-db").unwrap();
    assert_eq!(ok.target(), &KeychainTarget::File(PathBuf::from("/tmp/x/swarmhud-test.keychain-db")));
}

#[test]
fn memory_store_round_trip() {
    let mut m = MemoryKeyStore::default();
    provision(&mut m, 7, &keys()).unwrap();
    assert_eq!(m.len(), 5);
    assert_eq!(load_keys(&m, 7).unwrap(), keys());
    assert!(matches!(load_keys(&m, 8), Err(KeyError::Missing(_))));
    m.store(&KeyItem::new(7, "beacon"), b"zz").unwrap();
    assert!(matches!(load_keys(&m, 7), Err(KeyError::Corrupt(_))));
    assert_eq!(forget(&mut m, 7).unwrap(), 5);
    assert!(m.is_empty());
    assert_eq!(format!("{:?}", keys()), "SwarmKeys { .. }", "Debug never prints key material");
}

fn recording_store(kc: &Path) -> (KeychainStore, Arc<Mutex<Vec<BackendCall>>>) {
    let b = RecordingBackend::default();
    let calls = b.calls.clone();
    (KeychainStore::isolated(kc).unwrap().with_backend(Box::new(b)), calls)
}

#[test]
fn keychain_store_names_the_isolated_file_on_every_call_and_leaves_the_login_keychain_alone() {
    let before = (login_keychain_meta(), search_list());
    let kc = tmp("recording").join("swarmhud-test.keychain-db");
    let (mut store, calls) = recording_store(&kc);
    provision(&mut store, 42, &keys()).unwrap();
    provision(&mut store, 42, &keys()).unwrap();
    assert_eq!(load_keys(&store, 42).unwrap(), keys());
    assert_eq!(store.load(&KeyItem::new(42, "nope")).unwrap(), None);
    assert_eq!(forget(&mut store, 42).unwrap(), 5);
    assert_eq!(forget(&mut store, 42).unwrap(), 0);
    let calls = calls.lock().unwrap().clone();
    let ops: Vec<&str> = calls.iter().map(|c| c.op).collect();
    let n = |op: &str| ops.iter().filter(|o| **o == op).count();
    assert_eq!((n("add"), n("update"), n("copy"), n("delete")), (10, 5, 6, 10), "SecItemAdd, SecItemUpdate on duplicate, SecItemCopyMatching, SecItemDelete");
    assert_eq!(calls.len(), 31);
    for c in &calls {
        assert_eq!(c.target, KeychainTarget::File(kc.clone()), "call without the isolated keychain: {c:?}");
        assert!(c.service.starts_with("org.swarmhud.swarm."));
    }
    assert_eq!((login_keychain_meta(), search_list()), before, "login keychain file and search list unchanged");
}

fn contains(hay: &[u8], needle: &[u8]) -> bool { needle.len() <= hay.len() && hay.windows(needle.len()).any(|w| w == needle) }

#[test]
fn no_key_bytes_appear_in_any_spawned_process_argv() {
    let kc = tmp("argv").join("swarmhud-test.keychain-db");
    let (mut store, _calls) = recording_store(&kc);
    let k = keys();
    provision(&mut store, 5, &k).unwrap();
    provision(&mut store, 5, &k).unwrap();
    assert_eq!(load_keys(&store, 5).unwrap(), k);
    forget(&mut store, 5).unwrap();
    // 1. Runtime: every argv this crate spawned (none for store operations) carries no key bytes or key hex.
    let mut secrets: Vec<Vec<u8>> = vec![k.run.to_vec(), k.beacon.to_vec()];
    secrets.extend(k.pairs.iter().map(|p| p.to_vec()));
    let hexes: Vec<Vec<u8>> = secrets.iter().map(|s| hex(s).into_bytes()).collect();
    let spawned = spawned_argv();
    for argv in &spawned {
        for a in argv {
            let b = a.as_encoded_bytes();
            for s in secrets.iter().chain(hexes.iter()) { assert!(!contains(b, s), "key material in argv {argv:?}"); }
        }
    }
    assert!(spawned.iter().all(|a| a.get(1).map(|x| x == "delete-keychain").unwrap_or(false)), "only delete-keychain is ever spawned: {spawned:?}");
    // 2. The one spawn's argv is the keychain path only.
    let p = Path::new("/tmp/x/swarmhud-kc-0/test.keychain-db");
    assert_eq!(delete_keychain_args(p), vec![OsString::from("delete-keychain"), p.as_os_str().to_os_string()]);
    // 3. Source: one process spawn site in the crate, no "-w" password argument, SecItem calls present.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut spawn_sites = Vec::new();
    let mut all = String::new();
    for e in std::fs::read_dir(&src).unwrap() {
        let path = e.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        for (i, l) in text.lines().enumerate() {
            if (l.contains("Command::new") || l.contains("process::Command")) && !l.trim_start().starts_with("//") { spawn_sites.push(format!("{}:{}", path.display(), i + 1)); }
        }
        all.push_str(&text);
    }
    assert_eq!(spawn_sites.len(), 1, "{spawn_sites:?}");
    assert!(spawn_sites[0].contains("keychain.rs"));
    assert!(!all.contains("\"-w\"") && !all.contains("add-generic-password") && !all.contains("find-generic-password"));
    for api in ["ItemAddOptions", "update_item", "load_data(true)", ".delete()"] { assert!(all.contains(api), "{api}"); }
}

#[test]
fn real_temporary_keychain_round_trip_when_enabled() {
    if std::env::var("SWARMHUD_TEMP_KEYCHAIN").as_deref() != Ok("1") || !Path::new("/usr/bin/security").exists() { return; }
    let before = (login_keychain_meta(), search_list());
    let dir = tmp("temp-keychain");
    {
        let tk = TempKeychain::create(&dir).unwrap();
        assert!(tk.path().starts_with(&dir));
        let mut s = tk.store().unwrap();
        provision(&mut s, 9, &keys()).unwrap();
        assert_eq!(load_keys(&s, 9).unwrap(), keys());
        assert_eq!(forget(&mut s, 9).unwrap(), 5);
    }
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "temporary keychain directory removed");
    assert_eq!((login_keychain_meta(), search_list()), before);
}
