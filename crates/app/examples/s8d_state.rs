//! S8d fixture slot states for renders and the idle check: writes persisted S6/S7 repair-slot state files.
//! usage: cargo run -p swarmhud --example s8d_state -- DIR
//! DIR/canonical/repair-slot.state   bank A gen 1 (canonical tps_bar, CRC32 addd3577), self-test 2501+2501
//! DIR/bank_b_gen2/repair-slot.state bank B gen 2 (CANONICAL_V2 after the canonical module)
//! DIR/failed/repair-slot.state      factory image that fails its self-test (staged tps_bar bug)
//! DIR/corrupt/repair-slot.state     canonical with one byte flipped (state CRC32 mismatch)
//! DIR/inactive/repair-slot.state    empty slot (generation 0)
//! The fixture key is a fixed test key; the HUD's unkeyed read never needs it.
use std::path::Path;
use swarmhud_repair::fixtures::{BUGGY, CANONICAL, CANONICAL_V2};
use swarmhud_repair::{RepairSlot, SignedModule};

const KEY: [u8; 32] = [0x5a; 32];

fn module(w: &str) -> SignedModule { SignedModule::sign(&KEY, wat::parse_str(w).unwrap()) }

fn fresh(dir: &Path, name: &str) -> std::path::PathBuf {
    let d = dir.join(name);
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join(swarmhud::SLOT_STATE_FILE);
    let _ = std::fs::remove_file(&p);
    p
}

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("usage: s8d_state DIR"));
    let p = fresh(&dir, "canonical");
    RepairSlot::open(KEY, Some(p.clone())).unwrap().install(module(CANONICAL)).unwrap();
    let b = fresh(&dir, "bank_b_gen2");
    let s = RepairSlot::open(KEY, Some(b)).unwrap();
    s.install(module(CANONICAL)).unwrap();
    s.install(module(CANONICAL_V2)).unwrap();
    RepairSlot::open(KEY, Some(fresh(&dir, "failed"))).unwrap().seed(module(BUGGY)).unwrap();
    let mut bytes = std::fs::read(&p).unwrap();
    let i = bytes.len() / 2;
    bytes[i] = if bytes[i] == b'0' { b'1' } else { b'0' };
    std::fs::write(fresh(&dir, "corrupt"), bytes).unwrap();
    let body = format!("{}\nactive A\ngeneration 0\ncrc32 -\nbank A -\nbank B -\n", swarmhud_repair::slot::STATE_MAGIC);
    let crc = swarmhud_repair::crc32::crc32(body.as_bytes());
    std::fs::write(fresh(&dir, "inactive"), format!("{body}state-crc32 {crc:08x}\n")).unwrap();
    for n in ["canonical", "bank_b_gen2", "failed", "corrupt", "inactive"] {
        println!("{n} {:?}", swarmhud::read_slot(&dir.join(n).join(swarmhud::SLOT_STATE_FILE)));
    }
}
