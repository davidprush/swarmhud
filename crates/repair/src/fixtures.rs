//! WAT sources of the S6 test and measurement modules (text only; tests assemble them with the wat dev-dependency).

/// Canonical fix: x * 100 / 2500.
pub const CANONICAL: &str = r#"(module (func (export "tps_bar") (param i32) (result i32)
  local.get 0 i32.const 100 i32.mul i32.const 2500 i32.div_u))"#;
/// Same answers over 0..=2500, different bytes: x / 25.
pub const CANONICAL_V2: &str = r#"(module (func (export "tps_bar") (param i32) (result i32)
  local.get 0 i32.const 25 i32.div_u))"#;
/// The staged S1 bug: x / 2500 * 100 (fails 2475 of 2501 per direction).
pub const BUGGY: &str = r#"(module (func (export "tps_bar") (param i32) (result i32)
  local.get 0 i32.const 2500 i32.div_u i32.const 100 i32.mul))"#;
/// Plain x / 2500 (fails 2476 of 2501 per direction: x < 25 still gives 0).
pub const BUGGY_PLAIN: &str = r#"(module (func (export "tps_bar") (param i32) (result i32)
  local.get 0 i32.const 2500 i32.div_u))"#;
/// Infinite loop.
pub const INFINITE_LOOP: &str = r#"(module (func (export "tps_bar") (param i32) (result i32)
  (loop $l (br $l)) i32.const 0))"#;
/// Declares 2 pages (128 KiB) of memory, over the 64 KiB cap.
pub const MEMORY_TOO_BIG: &str = r#"(module (memory 2) (func (export "tps_bar") (param i32) (result i32)
  local.get 0 i32.const 25 i32.div_u))"#;
/// Grows memory past the cap on every call.
pub const MEMORY_GROW: &str = r#"(module (memory 1) (func (export "tps_bar") (param i32) (result i32)
  (drop (memory.grow (i32.const 1))) local.get 0 i32.const 25 i32.div_u))"#;
/// WASI import.
pub const WASI_IMPORT: &str = r#"(module (import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))
  (func (export "tps_bar") (param i32) (result i32) local.get 0 i32.const 25 i32.div_u))"#;
/// Host function import.
pub const HOST_IMPORT: &str = r#"(module (import "env" "now" (func (result i64)))
  (func (export "tps_bar") (param i32) (result i32) local.get 0 i32.const 25 i32.div_u))"#;
/// Imported memory.
pub const MEMORY_IMPORT: &str = r#"(module (import "env" "memory" (memory 1))
  (func (export "tps_bar") (param i32) (result i32) local.get 0 i32.const 25 i32.div_u))"#;
/// Wrong signature.
pub const WRONG_SIGNATURE: &str = r#"(module (func (export "tps_bar") (param i64) (result i64) local.get 0))"#;
/// No tps_bar export.
pub const NO_EXPORT: &str = r#"(module (func (export "other") (param i32) (result i32) local.get 0))"#;
/// Unbounded recursion.
pub const RECURSION: &str = r#"(module (func $f (export "tps_bar") (param i32) (result i32) local.get 0 call $f))"#;

/// Binary of [CANONICAL] (49 bytes; tests check it equals the assembled WAT). Used at run time by the S7 Doctor.
pub const CANONICAL_WASM: [u8; 49] = [
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // magic, version 1
    0x01, 0x06, 0x01, 0x60, 0x01, 0x7f, 0x01, 0x7f, // type: (i32) -> i32
    0x03, 0x02, 0x01, 0x00, // func 0: type 0
    0x07, 0x0b, 0x01, 0x07, b't', b'p', b's', b'_', b'b', b'a', b'r', 0x00, 0x00, // export "tps_bar" func 0
    0x0a, 0x0e, 0x01, 0x0c, 0x00, // code: one body, no locals
    0x20, 0x00, 0x41, 0xe4, 0x00, 0x6c, 0x41, 0xc4, 0x13, 0x6e, 0x0b, // local.get 0; i32.const 100; mul; i32.const 2500; div_u
];
/// Binary of [BUGGY] (49 bytes): the staged factory image of the S7 Owner.
pub const BUGGY_WASM: [u8; 49] = [
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
    0x01, 0x06, 0x01, 0x60, 0x01, 0x7f, 0x01, 0x7f,
    0x03, 0x02, 0x01, 0x00,
    0x07, 0x0b, 0x01, 0x07, b't', b'p', b's', b'_', b'b', b'a', b'r', 0x00, 0x00,
    0x0a, 0x0e, 0x01, 0x0c, 0x00,
    0x20, 0x00, 0x41, 0xc4, 0x13, 0x6e, 0x41, 0xe4, 0x00, 0x6c, 0x0b, // local.get 0; i32.const 2500; div_u; i32.const 100; mul
];
