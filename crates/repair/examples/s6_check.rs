//! S6 measurements (run by tools/s6_verify.sh): loop kill latency, memory cap, vector time, call latency,
//! persistence across a restart, and an idle phase for CPU sampling.
//! usage: cargo run --release -p swarmhud-repair --example s6_check -- STATE_DIR [IDLE_SECS]
//! Keys come from an isolated in-memory store; no Keychain is touched.
use std::time::{Duration, Instant};
use swarmhud_repair::fixtures as fx;
use swarmhud_repair::*;
use swarmhud_signing::keys::{provision, MemoryKeyStore, SwarmKeys};

fn show(s: &SlotStatus) -> String {
    let h = |c: Option<u32>| c.map(|c| format!("{c:08x}")).unwrap_or_else(|| "-".into());
    format!("active {:?} gen {} crc32 {} bank_a {} bank_b {}", s.active, s.generation, h(s.crc32), h(s.bank_a), h(s.bank_b))
}
fn ms(d: Duration) -> f64 { d.as_secs_f64() * 1e3 }
fn stats(v: &mut [f64]) -> String { v.sort_by(|a, b| a.partial_cmp(b).unwrap()); format!("min={:.3} median={:.3} max={:.3}", v[0], v[v.len() / 2], v[v.len() - 1]) }

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = std::path::PathBuf::from(a.get(1).expect("STATE_DIR"));
    let idle: u64 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("repair.state");
    let _ = std::fs::remove_file(&path);
    let mut store = MemoryKeyStore::default();
    let mut k = SwarmKeys::generate().unwrap();
    k.run = [9; 16];
    provision(&mut store, 9, &k).unwrap();
    let key = load_repair_key(&store, 9).unwrap();
    let w = |s: &str| SignedModule::sign(&key, wat::parse_str(s).unwrap());
    let mut fails = 0;
    let mut check = |name: &str, ok: bool| { println!("CHECK {name} {}", if ok { "PASS" } else { "FAIL" }); if !ok { fails += 1; } };

    println!("limits memory_cap_bytes={MEMORY_CAP_BYTES} table_cap_elements={TABLE_CAP_ELEMENTS} fuel_per_call={FUEL_PER_CALL} max_module_bytes={MAX_MODULE_BYTES} max_wasm_stack={}", sandbox::MAX_WASM_STACK);
    let sb = Sandbox::new().unwrap();
    let lm = sb.compile(&wat::parse_str(fx::INFINITE_LOOP).unwrap()).unwrap();
    let mut kill: Vec<f64> = (0..50).map(|_| { let t = Instant::now(); let r = sb.call(&lm, 1); assert_eq!(r, Err(RepairError::FuelExhausted)); ms(t.elapsed()) }).collect();
    let worst = kill.iter().cloned().fold(0.0, f64::max);
    println!("loop_kill_ms n=50 {}", stats(&mut kill));
    check("loop_killed_by_fuel_within_250ms", worst < 250.0);
    let big = sb.compile(&wat::parse_str(fx::MEMORY_TOO_BIG).unwrap()).unwrap();
    let e1 = sb.call(&big, 1);
    println!("memory_2_pages -> {e1:?}");
    let grow = sb.compile(&wat::parse_str(fx::MEMORY_GROW).unwrap()).unwrap();
    let e2 = sb.call(&grow, 1);
    println!("memory_grow_past_cap -> {e2:?}");
    check("memory_cap_enforced", e1.is_err() && e2.is_err());
    for (n, s) in [("wasi", fx::WASI_IMPORT), ("host", fx::HOST_IMPORT), ("memory", fx::MEMORY_IMPORT)] {
        let e = sb.compile(&wat::parse_str(s).unwrap()).err();
        println!("import_{n} -> {e:?}");
        check(&format!("import_{n}_refused"), matches!(e, Some(RepairError::Imports(_))));
    }

    let slot = RepairSlot::open(key, Some(path.clone())).unwrap();
    let t = Instant::now();
    let bug = slot.install(w(fx::BUGGY));
    println!("buggy x/2500*100 -> {bug:?} in {:.1} ms", ms(t.elapsed()));
    check("buggy_refused_2475", matches!(bug, Err(RepairError::TestFailed(r)) if r.total - r.forward_pass == 2475 && r.total - r.reverse_pass == 2475));
    let mut vt = Vec::new();
    let t = Instant::now();
    let i1 = slot.install(w(fx::CANONICAL)).unwrap();
    println!("install canonical -> bank {:?} gen {} crc32 {:08x} vectors {}+{} of {}+{} in {:.1} ms (install total {:.1} ms)",
        i1.bank, i1.generation, i1.crc32, i1.report.forward_pass, i1.report.reverse_pass, i1.report.total, i1.report.total, ms(i1.vector_time), ms(t.elapsed()));
    vt.push(ms(i1.vector_time));
    let i2 = slot.install(w(fx::CANONICAL_V2)).unwrap();
    vt.push(ms(i2.vector_time));
    println!("install v2 -> bank {:?} gen {} crc32 {:08x} vectors in {:.1} ms", i2.bank, i2.generation, i2.crc32, ms(i2.vector_time));
    for _ in 0..3 { slot.rollback().unwrap(); }
    let r = slot.install(w(fx::CANONICAL)).unwrap(); vt.push(ms(r.vector_time));
    println!("vector_time_ms (2501+2501, fresh instance per call) n={} {}", vt.len(), stats(&mut vt));
    let mut call: Vec<f64> = (0..2000).map(|x| { let t = Instant::now(); slot.tps_bar(x).unwrap(); ms(t.elapsed()) * 1e3 }).collect();
    println!("tps_bar_call_us n=2000 {}", stats(&mut call));
    let st = slot.status();
    println!("status {}", show(&st));
    drop(slot);
    let t = Instant::now();
    let re = RepairSlot::open(key, Some(path.clone())).unwrap();
    println!("restart reload+reverify {:.1} ms -> {}", ms(t.elapsed()), show(&re.status()));
    check("persistence_across_restart", re.status() == st && re.tps_bar(2500).map(|r| r.value) == Ok(100));
    let good = std::fs::read(&path).unwrap();
    let mut bad = good.clone(); let n = bad.len(); bad[n / 2] ^= 1;
    std::fs::write(&path, &bad).unwrap();
    let e = RepairSlot::open(key, Some(path.clone())).err();
    println!("tampered state -> {e:?}");
    check("tampered_state_refused", e.is_some());
    std::fs::write(&path, &good).unwrap();
    if idle > 0 {
        println!("IDLE start pid={} secs={idle}", std::process::id());
        std::thread::sleep(Duration::from_secs(idle));
        println!("IDLE end");
    }
    println!("S6_CHECK {}", if fails == 0 { "PASS" } else { "FAIL" });
    std::process::exit(if fails == 0 { 0 } else { 1 });
}
