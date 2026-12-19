//! S8d: the HUD reads the real S6/S7 repair-slot state (bank, generation, CRC32, self-test) and shows David's approved
//! S6-F2-LIVE / S6-F3-LIVE wording (2026-12-17 05:35 ET) only while the slot is live. Inactive, missing, unreadable,
//! corrupt or failed-self-test slots keep today's inactive wording exactly.

use std::path::{Path, PathBuf};
use swarmhud::{apply_slot, buffer_json, buffer_text, golden_fixture_path, golden_view, read_slot, render_buffer, slot_state_path, Fixture, SlotWatch, REF_COLS, REF_ROWS, SLOT_STATE_FILE};
use swarmhud_repair::fixtures::{BUGGY, CANONICAL, CANONICAL_V2};
use swarmhud_repair::{read_live, RepairError, RepairSlot, SignedModule};
use swarmhud_tui::{LiveSlot, Tab, Theme, ThemeId, ViewModel};

const KEY: [u8; 32] = [0x5a; 32];
const CANON: LiveSlot = LiveSlot { bank: 'A', generation: 1, crc32: 0xaddd_3577, forward_pass: 2501, reverse_pass: 2501 };

fn module(w: &str) -> SignedModule { SignedModule::sign(&KEY, wat::parse_str(w).unwrap()) }

struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("swarmhud-s8d-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn state(&self) -> PathBuf { self.0.join(SLOT_STATE_FILE) }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn canonical_state(d: &Dir) -> PathBuf {
    RepairSlot::open(KEY, Some(d.state())).unwrap().install(module(CANONICAL)).unwrap();
    d.state()
}

fn view(tab: Tab, slot: Option<LiveSlot>) -> ViewModel {
    let fx = Fixture::parse(&std::fs::read_to_string(golden_fixture_path()).unwrap(), "BotMachine recording");
    let mut vm = golden_view(&fx, swarmhud_tui::GlyphSet::Full);
    vm.tab = tab;
    apply_slot(&mut vm, slot);
    vm
}

fn text(tab: Tab, slot: Option<LiveSlot>, theme: &Theme) -> String { buffer_text(&render_buffer(&view(tab, slot), theme, REF_COLS, REF_ROWS)) }

fn themes() -> [Theme; 3] { [ThemeId::Huddy, ThemeId::Matrix, ThemeId::Fault].map(|id| Theme::new(id, swarmhud_tui::ColorMode::TrueColor)) }

/// Today's inactive wording, byte for byte against the slot-less view, in all three themes.
fn assert_inactive(slot: Option<LiveSlot>, what: &str) {
    assert_eq!(slot, None, "{what}: must not be live");
    for theme in themes() {
        for tab in [Tab::Apps, Tab::App] {
            let vm = view(tab, slot);
            assert!(!vm.app_active, "{what}");
            let base = view(tab, None);
            assert_eq!(buffer_json(&render_buffer(&vm, &theme, REF_COLS, REF_ROWS), &theme), buffer_json(&render_buffer(&base, &theme, REF_COLS, REF_ROWS), &theme), "{what}");
        }
        let t2 = text(Tab::Apps, slot, &theme);
        assert!(t2.contains("[1] [C] sysmon  OFF") && !t2.contains("READY"), "{what}: {t2}");
        let t3 = text(Tab::App, slot, &theme);
        assert!(t3.contains("APP :: sysmon [C] [OFF]") && t3.contains("sandboxed app slot: not active yet (S6)"), "{what}: {t3}");
        assert!(!t3.contains("[LIVE]") && !t3.contains("slot: ACTIVE") && !t3.contains("+2501 PASS"), "{what}: {t3}");
    }
}

#[test]
fn live_canonical_slot_reads_bank_a_gen_1_addd3577_2501_2501() {
    let d = Dir::new("canon");
    let slot = read_slot(&canonical_state(&d));
    assert_eq!(slot, Some(CANON));
    for theme in themes() {
        let t2 = text(Tab::Apps, slot, &theme);
        assert!(t2.contains("[1] [C] sysmon  READY") && !t2.contains(" OFF "), "{t2}");
        let t3 = text(Tab::App, slot, &theme);
        assert!(t3.contains("APP :: sysmon [C] [LIVE]"), "{t3}");
        assert!(t3.contains("sandboxed app slot: ACTIVE  bank A  gen 1"), "{t3}");
        assert!(t3.contains("CRC32 addd3577  self-test 2501+2501 PASS"), "{t3}");
        assert!(!t3.contains("not active yet"), "{t3}");
    }
}

#[test]
fn canonical_live_slot_is_byte_identical_to_the_s8c_approved_renders() {
    // golden/verify/s8c/fixture/f{2,3}_huddy_live.json render (tools/render_png.py, PxPlus VGA 8x16) to
    // after_live_f2_huddy.png 59da82dc... and after_live_f3_huddy.png e2479ba0...
    let d = Dir::new("bytes");
    let slot = read_slot(&canonical_state(&d));
    let theme = Theme::huddy();
    for (tab, name) in [(Tab::Apps, "f2_huddy_live.json"), (Tab::App, "f3_huddy_live.json")] {
        let want = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../golden/verify/s8c/fixture").join(name)).unwrap();
        assert_eq!(buffer_json(&render_buffer(&view(tab, slot), &theme, REF_COLS, REF_ROWS), &theme), want, "{name}");
    }
    for (tab, name) in [(Tab::Apps, "f2_huddy_off.json"), (Tab::App, "f3_huddy_off.json")] {
        let want = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../golden/verify/s8c/fixture").join(name)).unwrap();
        assert_eq!(buffer_json(&render_buffer(&view(tab, None), &theme, REF_COLS, REF_ROWS), &theme), want, "{name}");
    }
}

#[test]
fn live_values_are_real_not_constants_bank_b_gen_2() {
    let d = Dir::new("bankb");
    let s = RepairSlot::open(KEY, Some(d.state())).unwrap();
    s.install(module(CANONICAL)).unwrap();
    let i = s.install(module(CANONICAL_V2)).unwrap();
    assert_ne!(i.crc32, 0xaddd_3577);
    let slot = read_slot(&d.state()).unwrap();
    assert_eq!(slot, LiveSlot { bank: 'B', generation: 2, crc32: i.crc32, forward_pass: 2501, reverse_pass: 2501 });
    let t3 = text(Tab::App, Some(slot), &Theme::huddy());
    assert!(t3.contains("sandboxed app slot: ACTIVE  bank B  gen 2"), "{t3}");
    assert!(t3.contains(&format!("CRC32 {:08x}  self-test 2501+2501 PASS", i.crc32)), "{t3}");
    assert!(!t3.contains("addd3577") && !t3.contains("bank A"), "{t3}");
    // Formatting follows the values (zero-padded CRC32, any counts, any generation).
    let odd = LiveSlot { bank: 'B', generation: 17, crc32: 0x0000_0abc, forward_pass: 7, reverse_pass: 9 };
    let t3 = text(Tab::App, Some(odd), &Theme::huddy());
    assert!(t3.contains("sandboxed app slot: ACTIVE  bank B  gen 17") && t3.contains("CRC32 00000abc  self-test 7+9 PASS"), "{t3}");
}

#[test]
fn live_colours_follow_the_approved_tokens() {
    let d = Dir::new("colours");
    let slot = read_slot(&canonical_state(&d));
    for theme in themes() {
        for (tab, needle, fg) in [(Tab::Apps, "READY", theme.p.green), (Tab::App, "[LIVE]", theme.p.green), (Tab::App, "ACTIVE", theme.p.green), (Tab::App, "PASS", theme.p.green), (Tab::App, "addd3577", theme.p.text), (Tab::App, "  bank A", theme.p.muted)] {
            let buf = render_buffer(&view(tab, slot), &theme, REF_COLS, REF_ROWS);
            let t = buffer_text(&buf);
            let (y, line) = t.lines().enumerate().find(|(_, l)| l.contains(needle)).unwrap();
            let x = line[..line.find(needle).unwrap()].chars().count() as u16;
            assert_eq!(buf[(x + 2, y as u16)].fg, fg, "{needle}");
        }
    }
}

#[test]
fn inactive_empty_slot_keeps_the_inactive_wording() {
    let d = Dir::new("inactive");
    let body = format!("{}\nactive A\ngeneration 0\ncrc32 -\nbank A -\nbank B -\n", swarmhud_repair::slot::STATE_MAGIC);
    let crc = swarmhud_repair::crc32::crc32(body.as_bytes());
    std::fs::write(d.state(), format!("{body}state-crc32 {crc:08x}\n")).unwrap();
    assert_eq!(read_live(&d.state(), None), Ok(None));
    assert_inactive(read_slot(&d.state()), "inactive");
}

#[test]
fn missing_slot_keeps_the_inactive_wording() {
    let d = Dir::new("missing");
    assert!(matches!(read_live(&d.state(), None), Err(RepairError::Persist(_))));
    assert_inactive(read_slot(&d.state()), "missing file");
    assert_inactive(read_slot(&d.0.join("no-such-dir").join(SLOT_STATE_FILE)), "missing dir");
}

#[test]
fn unreadable_slot_keeps_the_inactive_wording() {
    let d = Dir::new("unreadable");
    std::fs::create_dir_all(d.state()).unwrap(); // a directory where the file should be
    assert_inactive(read_slot(&d.state()), "unreadable (directory)");
    let d2 = Dir::new("notutf8");
    std::fs::write(d2.state(), [0xff, 0xfe, 0x00, 0x80]).unwrap();
    assert_inactive(read_slot(&d2.state()), "unreadable (binary)");
}

#[test]
fn corrupt_slot_keeps_the_inactive_wording() {
    let d = Dir::new("corrupt");
    let p = canonical_state(&d);
    let good = std::fs::read(&p).unwrap();
    for i in [0, 25, good.len() / 2, good.len() - 3] {
        let mut b = good.clone();
        b[i] = if b[i] == b'0' { b'1' } else { b'0' };
        std::fs::write(&p, &b).unwrap();
        assert!(read_live(&p, None).is_err(), "flip at {i}");
        assert_inactive(read_slot(&p), "corrupt byte");
    }
    std::fs::write(&p, &good[..good.len() / 2]).unwrap();
    assert_inactive(read_slot(&p), "truncated");
    std::fs::write(&p, b"").unwrap();
    assert_inactive(read_slot(&p), "empty file");
    // A valid layout with the wrong key is refused when the key is known (MAC), and the HUD never shows an unsigned module.
    std::fs::write(&p, &good).unwrap();
    assert_eq!(read_live(&p, Some(&[1; 32])), Err(RepairError::BadMac));
    assert!(read_live(&p, Some(&KEY)).unwrap().is_some());
}

#[test]
fn failed_self_test_keeps_the_inactive_wording() {
    let d = Dir::new("failed");
    let i = RepairSlot::open(KEY, Some(d.state())).unwrap().seed(module(BUGGY)).unwrap();
    assert!(!i.report.ok());
    assert!(matches!(read_live(&d.state(), None), Err(RepairError::TestFailed(r)) if !r.ok()));
    assert_inactive(read_slot(&d.state()), "failed self-test");
}

#[test]
fn app_active_without_a_read_slot_stays_inactive() {
    let mut vm = view(Tab::App, None);
    vm.app_active = true; // never shows constants: the live wording needs real slot values
    let t = buffer_text(&render_buffer(&vm, &Theme::huddy(), REF_COLS, REF_ROWS));
    assert!(t.contains("[OFF]") && t.contains("sandboxed app slot: not active yet (S6)"), "{t}");
}

#[test]
fn slot_watch_rereads_only_on_change_at_the_tick() {
    let d = Dir::new("watch");
    let mut w = SlotWatch::new(Some(d.state()));
    assert_eq!((w.live(), w.reads()), (None, 1));
    for _ in 0..5 { w.refresh(); }
    assert_eq!(w.reads(), 1, "missing file: stat only");
    canonical_state(&d);
    w.refresh();
    assert_eq!((w.live(), w.reads()), (Some(CANON), 2));
    for _ in 0..5 { w.refresh(); }
    assert_eq!(w.reads(), 2, "unchanged file: stat only, no re-verify");
    let s = RepairSlot::open(KEY, Some(d.state())).unwrap();
    s.install(module(CANONICAL_V2)).unwrap();
    w.refresh();
    assert_eq!(w.live().map(|l| (l.bank, l.generation)), Some(('B', 2)));
    std::fs::remove_file(d.state()).unwrap();
    w.refresh();
    assert_eq!(w.live(), None);
    assert_eq!(SlotWatch::new(None).live(), None);
}

#[test]
fn slot_path_env_override_and_default() {
    let get = |m: &'static [(&'static str, &'static str)]| move |k: &str| m.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
    assert_eq!(slot_state_path(get(&[("SWARMHUD_SLOT_DIR", "/tmp/x"), ("HOME", "/Users/u")])), Some(PathBuf::from("/tmp/x/repair-slot.state")));
    assert_eq!(slot_state_path(get(&[("HOME", "/Users/u")])), Some(PathBuf::from("/Users/u/Library/Application Support/SwarmHUD/repair-slot.state")));
    assert_eq!(slot_state_path(get(&[("SWARMHUD_SLOT_DIR", ""), ("HOME", "/Users/u")])), Some(PathBuf::from("/Users/u/Library/Application Support/SwarmHUD/repair-slot.state")));
    assert_eq!(slot_state_path(get(&[])), None);
}

#[test]
fn forged_mac_with_valid_witness_is_refused_by_the_execution_path() {
    // State file layout: header, active, generation, crc32, "bank A <witness> <mac> <wasm>", "bank B ...", state-crc32.
    let d = Dir::new("forgedmac");
    let p = canonical_state(&d);
    let lines: Vec<String> = std::fs::read_to_string(&p).unwrap().lines().map(str::to_string).collect();
    let f: Vec<&str> = lines[4].split(' ').collect();
    assert_eq!(f.len(), 5);
    let mut mac: Vec<char> = f[3].chars().collect();
    mac[0] = if mac[0] == '0' { '1' } else { '0' }; // non-zero forged MAC, witness and module unchanged
    let mut out = lines.clone();
    out[4] = format!("bank A {} {} {}", f[2], mac.iter().collect::<String>(), f[4]);
    let body = out[..6].join("\n") + "\n";
    let crc = swarmhud_repair::crc32::crc32(body.as_bytes());
    std::fs::write(&p, format!("{body}state-crc32 {crc:08x}\n")).unwrap();
    // Execution/load path, with the real repair key: refused (BadMac).
    assert_eq!(RepairSlot::open(KEY, Some(p.clone())).err(), Some(RepairError::BadMac));
    assert_eq!(read_live(&p, Some(&KEY)).err(), Some(RepairError::BadMac));
    // The unkeyed HUD display read cannot see the forged MAC (documented in INTERFACES.md); it is display-only.
    assert!(read_live(&p, None).unwrap().is_some());
}
