//! The wasmtime sandbox: no WASI, no host imports, one exported function, capped memory, tables and fuel.
//!
//! A module may only export tps_bar(i32) -> i32. Any import at all (WASI, a host function, an imported memory,
//! table or global) is refused at load. Every call runs in a fresh Store + Instance with the limits below, so a
//! module cannot keep state between calls, see the clock, the filesystem, the network or the environment.

use crate::RepairError;
use wasmtime::{Config, Engine, ExternType, Instance, Module, Store, StoreLimits, StoreLimitsBuilder, Trap, TypedFunc, ValType};

/// Largest accepted module, checked before anything is parsed or compiled.
pub const MAX_MODULE_BYTES: usize = 64 * 1024;
/// Linear memory cap per instance: 64 KiB (one wasm page).
pub const MEMORY_CAP_BYTES: usize = 64 * 1024;
/// Table element cap per instance.
pub const TABLE_CAP_ELEMENTS: usize = 64;
/// Fuel per call (instantiation + start function + one tps_bar call). An infinite loop traps with OutOfFuel.
pub const FUEL_PER_CALL: u64 = 100_000;
/// Wasm stack cap (deep recursion traps with a stack overflow).
pub const MAX_WASM_STACK: usize = 128 * 1024;
/// The only export the slot calls.
pub const EXPORT: &str = "tps_bar";
/// Binary wasm module header (magic + version 1).
pub const WASM_MAGIC: [u8; 8] = *b"\0asm\x01\0\0\0";

/// One compiled-code engine shared by both banks.
#[derive(Clone)]
pub struct Sandbox { engine: Engine }

impl std::fmt::Debug for Sandbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("Sandbox { .. }") }
}

/// The store limits of every instance.
pub fn limits() -> StoreLimits {
    StoreLimitsBuilder::new()
        .memory_size(MEMORY_CAP_BYTES)
        .table_elements(TABLE_CAP_ELEMENTS)
        .instances(1)
        .memories(1)
        .tables(1)
        .trap_on_grow_failure(true)
        .build()
}

/// Size and header checks done before a module reaches the compiler.
pub fn check_shape(wasm: &[u8]) -> Result<(), RepairError> {
    if wasm.len() > MAX_MODULE_BYTES { return Err(RepairError::Oversized { len: wasm.len(), max: MAX_MODULE_BYTES }); }
    if !wasm.starts_with(&WASM_MAGIC) { return Err(RepairError::Malformed("not a binary wasm v1 module".into())); }
    Ok(())
}

impl Sandbox {
    /// A fuel-metered engine with a capped wasm stack.
    pub fn new() -> Result<Sandbox, RepairError> {
        let mut c = Config::new();
        c.consume_fuel(true);
        c.max_wasm_stack(MAX_WASM_STACK);
        let engine = Engine::new(&c).map_err(|e| RepairError::Fault(format!("engine: {e}")))?;
        Ok(Sandbox { engine })
    }

    /// Size/header check, compile, then refuse any import and require exactly tps_bar(i32) -> i32.
    pub fn compile(&self, wasm: &[u8]) -> Result<Module, RepairError> {
        check_shape(wasm)?;
        let m = Module::from_binary(&self.engine, wasm).map_err(|e| RepairError::Malformed(format!("{e}")))?;
        let imports: Vec<String> = m.imports().map(|i| format!("{}::{}", i.module(), i.name())).collect();
        if !imports.is_empty() { return Err(RepairError::Imports(imports)); }
        match m.get_export(EXPORT) {
            Some(ExternType::Func(f)) => {
                let p: Vec<ValType> = f.params().collect();
                let r: Vec<ValType> = f.results().collect();
                let ok = p.len() == 1 && matches!(p[0], ValType::I32) && r.len() == 1 && matches!(r[0], ValType::I32);
                if !ok { return Err(RepairError::BadExport(format!("{EXPORT} takes {} params and returns {} results, want (i32) -> i32", p.len(), r.len()))); }
            }
            Some(_) => return Err(RepairError::BadExport(format!("{EXPORT} is not a function"))),
            None => return Err(RepairError::BadExport(format!("no {EXPORT} export"))),
        }
        Ok(m)
    }

    /// A fresh instance with its own store and limits (no imports are supplied).
    pub fn instantiate(&self, module: &Module) -> Result<Running, RepairError> {
        let mut store = Store::new(&self.engine, limits());
        store.limiter(|l| l);
        store.set_fuel(FUEL_PER_CALL).map_err(|e| RepairError::Fault(format!("fuel: {e}")))?;
        let inst = Instance::new(&mut store, module, &[]).map_err(classify)?;
        let f = inst.get_typed_func::<i32, i32>(&mut store, EXPORT).map_err(|e| RepairError::BadExport(format!("{e}")))?;
        Ok(Running { store, f })
    }

    /// One call in a fresh instance.
    pub fn call(&self, module: &Module, x: u32) -> Result<u32, RepairError> { self.instantiate(module)?.call(x) }
}

/// A live instance (one store).
pub struct Running { store: Store<StoreLimits>, f: TypedFunc<i32, i32> }

impl Running {
    /// Call tps_bar with a fresh fuel budget.
    pub fn call(&mut self, x: u32) -> Result<u32, RepairError> {
        let x = i32::try_from(x).map_err(|_| RepairError::Fault(format!("input {x} out of range")))?;
        self.store.set_fuel(FUEL_PER_CALL).map_err(|e| RepairError::Fault(format!("fuel: {e}")))?;
        let v = self.f.call(&mut self.store, x).map_err(classify)?;
        u32::try_from(v).map_err(|_| RepairError::Fault(format!("negative result {v}")))
    }
}

fn classify(e: wasmtime::Error) -> RepairError {
    match e.downcast_ref::<Trap>() {
        Some(Trap::OutOfFuel) => RepairError::FuelExhausted,
        Some(t) => RepairError::Trap(t.to_string()),
        None => RepairError::Fault(format!("{e:#}").replace('\n', " ")),
    }
}
