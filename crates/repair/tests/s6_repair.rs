//! S6 repair slot tests: sandbox, limits, signed load checks, A/B swap, rollback, persistence.
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use swarmhud_repair::fixtures as fx;
use swarmhud_repair::{oracle, repair_key, load_repair_key, Bank, RepairError, RepairSlot, Sandbox, SignedModule, MAX_MODULE_BYTES};
use swarmhud_signing::keys::{provision, MemoryKeyStore, SwarmKeys};

fn keys() -> SwarmKeys { SwarmKeys { run: [7; 16], beacon: [0x42; 32], pairs: [[1; 32], [2; 32], [3; 32]] } }
fn key() -> [u8; 32] {
    // Isolated store only (never a login Keychain).
    let mut s = MemoryKeyStore::default();
    provision(&mut s, 7, &keys()).unwrap();
    load_repair_key(&s, 7).unwrap()
}
fn wasm(src: &str) -> Vec<u8> { wat::parse_str(src).unwrap() }
fn signed(src: &str) -> SignedModule { SignedModule::sign(&key(), wasm(src)) }
fn tmp(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("s6").join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.join("repair.state")
}
fn slot() -> RepairSlot { RepairSlot::open(key(), None).unwrap() }
fn live(s: &RepairSlot) -> RepairSlot { let _ = s; slot() }

#[test]
fn key_comes_from_the_swarm_store() {
    assert_eq!(key(), repair_key(&keys()));
    let mut other = keys(); other.beacon[0] ^= 1;
    assert_ne!(key(), repair_key(&other));
}

#[test]
fn t7_canonical_fix_passes_2501_forward_and_2501_reverse() {
    let s = slot();
    assert_eq!(s.tps_bar(5), Err(RepairError::Empty));
    let i = s.install(signed(fx::CANONICAL)).unwrap();
    assert_eq!((i.report.forward_pass, i.report.reverse_pass, i.report.total), (2501, 2501, 2501));
    assert_eq!((i.bank, i.generation), (Bank::A, 1));
    for x in [0, 25, 1250, 2499, 2500] { assert_eq!(s.tps_bar(x).unwrap().value, oracle(x)); }
    eprintln!("S6 canonical vectors 2501+2501 in {:?}", i.vector_time);
}

#[test]
fn t2_vector_failure_rolls_back_cleanly() {
    let s = slot();
    s.install(signed(fx::CANONICAL)).unwrap();
    let before = s.status();
    match s.install(signed(fx::BUGGY)) {
        Err(RepairError::TestFailed(r)) => { assert_eq!((r.total - r.forward_pass, r.total - r.reverse_pass), (2475, 2475)); }
        e => panic!("{e:?}"),
    }
    match s.install(signed(fx::BUGGY_PLAIN)) {
        Err(RepairError::TestFailed(r)) => { assert_eq!((r.total - r.forward_pass, r.total - r.reverse_pass), (2476, 2476)); }
        e => panic!("{e:?}"),
    }
    assert_eq!(s.status(), before);
    assert_eq!(s.tps_bar(2500).unwrap().value, 100);
}

fn refused(s: &RepairSlot, m: SignedModule) -> RepairError {
    let before = s.status();
    let e = s.install(m).unwrap_err();
    assert_eq!(s.status(), before, "slot changed after {e:?}");
    e
}

#[test]
fn t3_corrupt_forged_oversized_loop_memory_are_refused() {
    let s = slot();
    s.install(signed(fx::CANONICAL)).unwrap();
    // corrupted after signing
    let mut m = signed(fx::CANONICAL_V2); let n = m.wasm.len(); m.wasm[n - 1] ^= 0xff;
    assert_eq!(refused(&s, m), RepairError::BadMac);
    // corrupted then signed (malformed binary)
    let mut w = wasm(fx::CANONICAL_V2); let n = w.len(); w.truncate(n - 3);
    assert!(matches!(refused(&s, SignedModule::sign(&key(), w)), RepairError::Malformed(_)));
    assert!(matches!(refused(&s, SignedModule::sign(&key(), b"not wasm at all".to_vec())), RepairError::Malformed(_)));
    // forged: other key, and unsigned
    let mut fk = key(); fk[0] ^= 1;
    assert_eq!(refused(&s, SignedModule::sign(&fk, wasm(fx::CANONICAL_V2))), RepairError::BadMac);
    assert_eq!(refused(&s, SignedModule::unsigned(wasm(fx::CANONICAL_V2))), RepairError::Unsigned);
    // oversized: a valid module padded with a custom section past the cap
    let mut big = wasm(fx::CANONICAL_V2);
    let pad = MAX_MODULE_BYTES; // payload: name len 1 + "p" + pad bytes
    big.push(0);
    let mut len = (2 + pad) as u32;
    loop { let b = (len & 0x7f) as u8; len >>= 7; if len == 0 { big.push(b); break; } big.push(b | 0x80); }
    big.push(1); big.push(b'p'); big.extend(std::iter::repeat_n(0u8, pad));
    assert!(matches!(refused(&s, SignedModule::sign(&key(), big)), RepairError::Oversized { .. }));
    // infinite loop: killed by fuel
    let t = Instant::now();
    assert_eq!(refused(&s, signed(fx::INFINITE_LOOP)), RepairError::FuelExhausted);
    eprintln!("S6 infinite loop refused in {:?}", t.elapsed());
    // memory: over the cap at instantiation, and growth past the cap
    assert!(matches!(refused(&s, signed(fx::MEMORY_TOO_BIG)), RepairError::Fault(_) | RepairError::Trap(_)));
    assert!(matches!(refused(&s, signed(fx::MEMORY_GROW)), RepairError::Fault(_) | RepairError::Trap(_)));
    assert!(matches!(refused(&s, signed(fx::RECURSION)), RepairError::Trap(_) | RepairError::FuelExhausted));
    assert!(matches!(refused(&s, signed(fx::WRONG_SIGNATURE)), RepairError::BadExport(_)));
    assert!(matches!(refused(&s, signed(fx::NO_EXPORT)), RepairError::BadExport(_)));
    assert_eq!(s.tps_bar(1250).unwrap().value, 50);
}

#[test]
fn infinite_loop_is_killed_within_bound() {
    let sb = Sandbox::new().unwrap();
    let m = sb.compile(&wasm(fx::INFINITE_LOOP)).unwrap();
    let mut worst = 0f64;
    for _ in 0..20 {
        let t = Instant::now();
        assert_eq!(sb.call(&m, 1), Err(RepairError::FuelExhausted));
        worst = worst.max(t.elapsed().as_secs_f64() * 1e3);
    }
    eprintln!("S6 loop kill worst {worst:.3} ms");
    assert!(worst < 250.0, "{worst} ms");
}

#[test]
fn t8_any_wasi_or_host_import_is_refused() {
    let s = slot();
    for (src, name) in [(fx::WASI_IMPORT, "wasi_snapshot_preview1::fd_write"), (fx::HOST_IMPORT, "env::now"), (fx::MEMORY_IMPORT, "env::memory")] {
        assert_eq!(refused(&s, signed(src)), RepairError::Imports(vec![name.to_string()]));
    }
    assert_eq!(s.tps_bar(1), Err(RepairError::Empty));
}

#[test]
fn t5_witness_mismatch_is_refused() {
    let s = slot();
    let w = wasm(fx::CANONICAL);
    let mut bad = swarmhud_signing::sha::sha256(&w); bad[31] ^= 1;
    assert_eq!(refused(&s, SignedModule::sign_with_witness(&key(), w, bad)), RepairError::WitnessMismatch);
}

fn hammer(s: Arc<RepairSlot>, stop: Arc<AtomicBool>, calls: Arc<AtomicU64>) -> std::thread::JoinHandle<Result<(), String>> {
    std::thread::spawn(move || {
        let mut last = 0u64; let mut x = 0u32;
        while !stop.load(Ordering::Relaxed) {
            x = (x * 7 + 13) % 2501;
            let r = s.tps_bar(x).map_err(|e| format!("x={x}: {e:?}"))?;
            if r.value != oracle(x) { return Err(format!("x={x} got {}", r.value)); }
            if r.generation < last { return Err(format!("generation went back {last} -> {}", r.generation)); }
            last = r.generation;
            calls.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    })
}

#[test]
fn t1_swap_under_concurrent_reads() {
    let s = Arc::new(slot());
    s.install(signed(fx::CANONICAL)).unwrap();
    let stop = Arc::new(AtomicBool::new(false)); let calls = Arc::new(AtomicU64::new(0));
    let hs: Vec<_> = (0..4).map(|_| hammer(s.clone(), stop.clone(), calls.clone())).collect();
    let mut gens = vec![s.status().generation];
    for i in 0..6 {
        let src = if i % 2 == 0 { fx::CANONICAL_V2 } else { fx::CANONICAL };
        let r = s.install(signed(src)).unwrap();
        gens.push(r.generation);
        assert!(s.install(signed(fx::BUGGY)).is_err());
    }
    stop.store(true, Ordering::Relaxed);
    for h in hs { h.join().unwrap().unwrap(); }
    assert!(gens.windows(2).all(|w| w[1] == w[0] + 1), "{gens:?}");
    eprintln!("S6 swap under reads: {} reads, 0 errors, generations {gens:?}", calls.load(Ordering::Relaxed));
    assert!(calls.load(Ordering::Relaxed) > 0);
}

#[test]
fn t4_rollback_while_busy() {
    let s = Arc::new(slot());
    assert_eq!(s.rollback(), Err(RepairError::NoRollback));
    let a = s.install(signed(fx::CANONICAL)).unwrap();
    assert_eq!(s.rollback(), Err(RepairError::NoRollback));
    let b = s.install(signed(fx::CANONICAL_V2)).unwrap();
    assert_eq!((a.bank, b.bank), (Bank::A, Bank::B));
    let stop = Arc::new(AtomicBool::new(false)); let calls = Arc::new(AtomicU64::new(0));
    let hs: Vec<_> = (0..4).map(|_| hammer(s.clone(), stop.clone(), calls.clone())).collect();
    while calls.load(Ordering::Relaxed) < 1000 { std::thread::sleep(std::time::Duration::from_millis(1)); }
    let mut g = s.status().generation;
    for i in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        let st = s.rollback().unwrap();
        assert_eq!(st.generation, g + 1); g = st.generation;
        assert_eq!(st.active, if i % 2 == 0 { Bank::A } else { Bank::B });
        assert_eq!(st.crc32, if i % 2 == 0 { Some(a.crc32) } else { Some(b.crc32) });
    }
    stop.store(true, Ordering::Relaxed);
    for h in hs { h.join().unwrap().unwrap(); }
    eprintln!("S6 rollback x20 while busy: {} reads, 0 errors", calls.load(Ordering::Relaxed));
    assert!(calls.load(Ordering::Relaxed) > 1000);
}

#[test]
fn t6_persistence_across_restart_and_tamper_refusal() {
    let p = tmp("persist");
    let st = {
        let s = RepairSlot::open(key(), Some(p.clone())).unwrap();
        s.install(signed(fx::CANONICAL)).unwrap();
        s.install(signed(fx::CANONICAL_V2)).unwrap();
        s.rollback().unwrap();
        assert!(s.install(signed(fx::BUGGY)).is_err());
        s.status()
    };
    assert_eq!((st.active, st.generation), (Bank::A, 3));
    assert!(!p.with_extension("state.tmp").exists());
    let s2 = RepairSlot::open(key(), Some(p.clone())).unwrap();
    assert_eq!(s2.status(), st);
    assert_eq!(s2.tps_bar(2500).unwrap(), swarmhud_repair::Reading { value: 100, bank: Bank::A, generation: 3 });
    // wrong key
    let mut fk = key(); fk[5] ^= 1;
    assert!(RepairSlot::open(fk, Some(p.clone())).is_err());
    let good = std::fs::read_to_string(&p).unwrap();
    let crc = |body: &str| format!("{body}state-crc32 {:08x}\n", swarmhud_repair::crc32::crc32(body.as_bytes()));
    let body_of = |t: &str| { let i = t.trim_end().rfind('\n').unwrap() + 1; t[..i].to_string() };
    let write = |t: &str| std::fs::write(&p, t).unwrap();
    // 1. flipped generation, CRC left alone
    write(&good.replace("generation 3", "generation 9"));
    assert!(matches!(RepairSlot::open(key(), Some(p.clone())), Err(RepairError::Tampered(_))));
    // 2. module byte changed and state CRC recomputed -> MAC refuses
    let body = body_of(&good);
    let line = body.lines().find(|l| l.starts_with("bank A ")).unwrap().to_string();
    let mut chars: Vec<char> = line.chars().collect(); let n = chars.len(); chars[n - 1] = if chars[n - 1] == '0' { '1' } else { '0' };
    let t2: String = chars.into_iter().collect();
    write(&crc(&body.replace(&line, &t2)));
    assert_eq!(RepairSlot::open(key(), Some(p.clone())).unwrap_err(), RepairError::BadMac);
    // 3. active CRC32 line changed and state CRC recomputed
    let cl = body.lines().find(|l| l.starts_with("crc32 ")).unwrap().to_string();
    write(&crc(&body.replace(&cl, "crc32 deadbeef")));
    assert!(matches!(RepairSlot::open(key(), Some(p.clone())), Err(RepairError::Tampered(_))));
    // 4. active pointer flipped to the other bank without updating crc32
    write(&crc(&body.replace("active A", "active B")));
    assert!(matches!(RepairSlot::open(key(), Some(p.clone())), Err(RepairError::Tampered(_))));
    // 5. truncated file
    write(&good[..good.len() / 2]);
    assert!(RepairSlot::open(key(), Some(p.clone())).is_err());
    // the untouched file still loads
    write(&good);
    assert_eq!(RepairSlot::open(key(), Some(p)).unwrap().status(), st);
}

#[test]
fn readers_never_see_an_unverified_bank() {
    let s = slot();
    let _ = live(&s);
    s.install(signed(fx::CANONICAL)).unwrap();
    for src in [fx::BUGGY, fx::INFINITE_LOOP, fx::WASI_IMPORT] { assert!(s.install(signed(src)).is_err()); }
    let r = s.tps_bar(2499).unwrap();
    assert_eq!((r.value, r.bank, r.generation), (99, Bank::A, 1));
}

#[test]
fn binary_fixtures_match_the_wat_and_seed_self_test() {
    assert_eq!(wasm(fx::CANONICAL), fx::CANONICAL_WASM.to_vec());
    assert_eq!(wasm(fx::BUGGY), fx::BUGGY_WASM.to_vec());
    let s = slot();
    let seeded = s.seed(SignedModule::sign(&key(), fx::BUGGY_WASM.to_vec())).unwrap();
    assert_eq!((seeded.bank, seeded.generation, seeded.report.total - seeded.report.forward_pass), (Bank::A, 1, 2475));
    assert!(s.seed(signed(fx::CANONICAL)).is_err());
    assert!(!s.self_test().unwrap().ok());
    let i = s.install(SignedModule::sign(&key(), fx::CANONICAL_WASM.to_vec())).unwrap();
    assert_eq!((i.bank, i.generation, i.crc32), (Bank::B, 2, 0xaddd_3577));
    assert!(s.self_test().unwrap().ok());
    assert_eq!(s.signed(Bank::B).unwrap().wasm, fx::CANONICAL_WASM.to_vec());
}
