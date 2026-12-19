//! macOS FFI: IOKit (IOAccelerator, AppleSMC), private IOHID event system, mach VM stats, notify.
//! Every handle is optional; a failed open means that value stays unavailable.

use super::{Sensor, Thermal};
use std::ffi::{c_char, c_void, CString};
use std::ptr;

type CFTypeRef = *const c_void;
type IoObject = u32;
type MachPort = u32;
type KernReturn = i32;

const UTF8: u32 = 0x0800_0100;
const CF_NUMBER_SINT32: isize = 3;
const CF_NUMBER_SINT64: isize = 4;
const HID_TEMPERATURE: i64 = 15;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFAllocatorDefault: CFTypeRef;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFStringCreateWithCString(alloc: CFTypeRef, s: *const c_char, enc: u32) -> CFTypeRef;
    fn CFStringGetCString(s: CFTypeRef, buf: *mut c_char, len: isize, enc: u32) -> u8;
    fn CFRelease(cf: CFTypeRef);
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFNumberCreate(alloc: CFTypeRef, ty: isize, val: *const c_void) -> CFTypeRef;
    fn CFNumberGetValue(n: CFTypeRef, ty: isize, out: *mut c_void) -> u8;
    fn CFDictionaryGetValue(d: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn CFDictionaryCreate(alloc: CFTypeRef, keys: *const CFTypeRef, values: *const CFTypeRef, n: isize, kcb: *const c_void, vcb: *const c_void) -> CFTypeRef;
    fn CFArrayGetCount(a: CFTypeRef) -> isize;
    fn CFArrayGetValueAtIndex(a: CFTypeRef, i: isize) -> CFTypeRef;
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFTypeRef;
    fn IOServiceGetMatchingServices(main: MachPort, matching: CFTypeRef, it: *mut IoObject) -> KernReturn;
    fn IOIteratorNext(it: IoObject) -> IoObject;
    fn IOObjectRelease(o: IoObject) -> KernReturn;
    fn IORegistryEntryCreateCFProperty(entry: IoObject, key: CFTypeRef, alloc: CFTypeRef, opts: u32) -> CFTypeRef;
    fn IOServiceOpen(svc: IoObject, task: MachPort, ty: u32, conn: *mut IoObject) -> KernReturn;
    fn IOServiceClose(conn: IoObject) -> KernReturn;
    fn IOConnectCallStructMethod(conn: IoObject, sel: u32, input: *const c_void, insz: usize, out: *mut c_void, outsz: *mut usize) -> KernReturn;
}

extern "C" {
    static mach_task_self_: MachPort;
    fn mach_host_self() -> MachPort;
    fn host_statistics64(host: MachPort, flavor: i32, info: *mut i32, count: *mut u32) -> KernReturn;
    fn notify_register_check(name: *const c_char, token: *mut i32) -> u32;
    fn notify_get_state(token: i32, state: *mut u64) -> u32;
}

/// Owned CF object, released on drop.
struct Cf(CFTypeRef);
impl Cf {
    fn new(p: CFTypeRef) -> Option<Cf> { (!p.is_null()).then_some(Cf(p)) }
    fn str(s: &str) -> Option<Cf> {
        let c = CString::new(s).ok()?;
        // SAFETY: valid C string; returns +1 or null.
        Cf::new(unsafe { CFStringCreateWithCString(kCFAllocatorDefault, c.as_ptr(), UTF8) })
    }
}
impl Drop for Cf {
    fn drop(&mut self) {
        // SAFETY: we own one reference.
        unsafe { CFRelease(self.0) }
    }
}

fn cf_number_i64(n: CFTypeRef) -> Option<i64> {
    // SAFETY: type-checked before reading.
    unsafe {
        if n.is_null() || CFGetTypeID(n) != CFNumberGetTypeID() { return None; }
        let mut v: i64 = 0;
        (CFNumberGetValue(n, CF_NUMBER_SINT64, (&mut v as *mut i64).cast()) != 0).then_some(v)
    }
}

fn cf_string(s: CFTypeRef) -> Option<String> {
    // SAFETY: type-checked; buffer length passed.
    unsafe {
        if s.is_null() || CFGetTypeID(s) != CFStringGetTypeID() { return None; }
        let mut buf = [0 as c_char; 256];
        if CFStringGetCString(s, buf.as_mut_ptr(), buf.len() as isize, UTF8) == 0 { return None; }
        Some(std::ffi::CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned())
    }
}

fn reg_prop(entry: IoObject, key: &str) -> Option<Cf> {
    let k = Cf::str(key)?;
    // SAFETY: valid entry and key; returns +1 or null.
    Cf::new(unsafe { IORegistryEntryCreateCFProperty(entry, k.0, kCFAllocatorDefault, 0) })
}

fn services(class: &str) -> Vec<IoObject> {
    let Ok(c) = CString::new(class) else { return Vec::new() };
    let mut out = Vec::new();
    // SAFETY: IOServiceMatching returns a dict consumed by IOServiceGetMatchingServices.
    unsafe {
        let m = IOServiceMatching(c.as_ptr());
        if m.is_null() { return out; }
        let mut it: IoObject = 0;
        if IOServiceGetMatchingServices(0, m, &mut it) != 0 { return out; }
        loop {
            let s = IOIteratorNext(it);
            if s == 0 { break; }
            out.push(s);
        }
        IOObjectRelease(it);
    }
    out
}

// ---- SMC -------------------------------------------------------------------------------------
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SmcVers { major: u8, minor: u8, build: u8, reserved: u8, release: u16 }
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SmcPLimit { version: u16, length: u16, cpu: u32, gpu: u32, mem: u32 }
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SmcKeyInfo { data_size: u32, data_type: u32, data_attributes: u8 }
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SmcKeyData { key: u32, vers: SmcVers, p_limit: SmcPLimit, key_info: SmcKeyInfo, result: u8, status: u8, data8: u8, data32: u32, bytes: [u8; 32] }
const _: () = assert!(std::mem::size_of::<SmcKeyData>() == 80);

const SMC_READ_BYTES: u8 = 5;
const SMC_READ_INDEX: u8 = 8;
const SMC_READ_KEYINFO: u8 = 9;
const FLT: u32 = u32::from_be_bytes(*b"flt ");

struct Smc { conn: IoObject }
impl Smc {
    fn open() -> Option<Smc> {
        let mut found = None;
        for s in services("AppleSMC") {
            if found.is_none() {
                let mut conn: IoObject = 0;
                // SAFETY: valid service and task port.
                if unsafe { IOServiceOpen(s, mach_task_self_, 0, &mut conn) } == 0 {
                    let smc = Smc { conn };
                    if smc.read_u32_be(u32::from_be_bytes(*b"#KEY")).is_some() { found = Some(smc); }
                }
            }
            // SAFETY: release our reference to the service.
            unsafe { IOObjectRelease(s) };
        }
        found
    }
    fn call(&self, input: &SmcKeyData) -> Option<SmcKeyData> {
        let mut out = SmcKeyData::default();
        let mut n = std::mem::size_of::<SmcKeyData>();
        // SAFETY: both buffers are 80-byte SmcKeyData; selector 2 = KERNEL_INDEX_SMC.
        let r = unsafe { IOConnectCallStructMethod(self.conn, 2, (input as *const SmcKeyData).cast(), n, (&mut out as *mut SmcKeyData).cast(), &mut n) };
        (r == 0 && out.result == 0).then_some(out)
    }
    fn info(&self, key: u32) -> Option<SmcKeyInfo> {
        self.call(&SmcKeyData { key, data8: SMC_READ_KEYINFO, ..Default::default() }).map(|o| o.key_info)
    }
    fn read(&self, key: u32, info: SmcKeyInfo) -> Option<[u8; 32]> {
        self.call(&SmcKeyData { key, key_info: info, data8: SMC_READ_BYTES, ..Default::default() }).map(|o| o.bytes)
    }
    fn read_u32_be(&self, key: u32) -> Option<u32> {
        let i = self.info(key)?;
        let b = self.read(key, i)?;
        Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn key_at(&self, i: u32) -> Option<u32> {
        self.call(&SmcKeyData { data8: SMC_READ_INDEX, data32: i, ..Default::default() }).map(|o| o.key)
    }
    fn read_flt(&self, key: u32, info: SmcKeyInfo) -> Option<f32> {
        if info.data_type != FLT || info.data_size != 4 { return None; }
        let b = self.read(key, info)?;
        let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        (v.is_finite() && v > 0.0 && v < 150.0).then_some(v)
    }
    /// All float temperature keys starting with the prefix (e.g. "Tg").
    fn temp_keys(&self, prefix: &[u8]) -> Vec<(u32, SmcKeyInfo)> {
        let n = self.read_u32_be(u32::from_be_bytes(*b"#KEY")).unwrap_or(0).min(8192);
        (0..n).filter_map(|i| self.key_at(i))
            .filter(|k| k.to_be_bytes().starts_with(prefix))
            .filter_map(|k| self.info(k).map(|i| (k, i)))
            .filter(|(_, i)| i.data_type == FLT && i.data_size == 4)
            .collect()
    }
}
impl Drop for Smc {
    fn drop(&mut self) {
        // SAFETY: we opened this connection.
        unsafe { IOServiceClose(self.conn) };
    }
}

fn key_name(k: u32) -> String { String::from_utf8_lossy(&k.to_be_bytes()).into_owned() }

// ---- Private IOHID event system, resolved at run time --------------------------------------
// These symbols are private. Linking them directly would make the whole binary fail to launch if a
// macOS update removed or renamed one. They are looked up with dlsym instead; if any is missing the
// GPU temperature falls back to the SMC, else it is unavailable ("--"). No crash.
type FnCreate = unsafe extern "C" fn(CFTypeRef) -> CFTypeRef;
type FnMatch = unsafe extern "C" fn(CFTypeRef, CFTypeRef) -> i32;
type FnCopy = unsafe extern "C" fn(CFTypeRef) -> CFTypeRef;
type FnProp = unsafe extern "C" fn(CFTypeRef, CFTypeRef) -> CFTypeRef;
type FnEvent = unsafe extern "C" fn(CFTypeRef, i64, i32, i64) -> CFTypeRef;
type FnFloat = unsafe extern "C" fn(CFTypeRef, i32) -> f64;

#[derive(Clone, Copy)]
struct HidApi {
    create: FnCreate,
    set_matching: FnMatch,
    copy_services: FnCopy,
    copy_property: FnProp,
    copy_event: FnEvent,
    float_value: FnFloat,
}

fn dlsym_fn(name: &str) -> Option<*mut c_void> {
    let c = CString::new(name).ok()?;
    // SAFETY: RTLD_DEFAULT searches loaded images; the pointer is only used as a function after a
    // null check, and the signatures below match IOKit's exports.
    let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c.as_ptr()) };
    (!p.is_null()).then_some(p)
}

/// Resolve the private API, or None if any symbol is missing. SWARMHUD_SIMULATE_HID_FAILURE=1
/// simulates a macOS update that removed it (tests).
fn hid_api() -> Option<HidApi> {
    if std::env::var("SWARMHUD_SIMULATE_HID_FAILURE").as_deref() == Ok("1") { return None; }
    // SAFETY: each pointer comes from dlsym for the symbol with this exact signature.
    unsafe {
        Some(HidApi {
            create: std::mem::transmute::<*mut c_void, FnCreate>(dlsym_fn("IOHIDEventSystemClientCreate")?),
            set_matching: std::mem::transmute::<*mut c_void, FnMatch>(dlsym_fn("IOHIDEventSystemClientSetMatching")?),
            copy_services: std::mem::transmute::<*mut c_void, FnCopy>(dlsym_fn("IOHIDEventSystemClientCopyServices")?),
            copy_property: std::mem::transmute::<*mut c_void, FnProp>(dlsym_fn("IOHIDServiceClientCopyProperty")?),
            copy_event: std::mem::transmute::<*mut c_void, FnEvent>(dlsym_fn("IOHIDServiceClientCopyEvent")?),
            float_value: std::mem::transmute::<*mut c_void, FnFloat>(dlsym_fn("IOHIDEventGetFloatValue")?),
        })
    }
}

// ---- IOHID -----------------------------------------------------------------------------------
struct Hid { _client: Cf, services: Cf, api: HidApi }
impl Hid {
    fn open() -> Option<Hid> {
        // SAFETY: private but exported IOKit API; every object is null-checked and owned.
        unsafe {
            let api = hid_api()?;
            let client = Cf::new((api.create)(kCFAllocatorDefault))?;
            let page: i32 = 0xff00;
            let usage: i32 = 5;
            let k1 = Cf::str("PrimaryUsagePage")?;
            let k2 = Cf::str("PrimaryUsage")?;
            let v1 = Cf::new(CFNumberCreate(kCFAllocatorDefault, CF_NUMBER_SINT32, (&page as *const i32).cast()))?;
            let v2 = Cf::new(CFNumberCreate(kCFAllocatorDefault, CF_NUMBER_SINT32, (&usage as *const i32).cast()))?;
            let keys = [k1.0, k2.0];
            let vals = [v1.0, v2.0];
            let dict = Cf::new(CFDictionaryCreate(kCFAllocatorDefault, keys.as_ptr(), vals.as_ptr(), 2,
                &kCFTypeDictionaryKeyCallBacks as *const c_void, &kCFTypeDictionaryValueCallBacks as *const c_void))?;
            (api.set_matching)(client.0, dict.0);
            let services = Cf::new((api.copy_services)(client.0))?;
            Some(Hid { _client: client, services, api })
        }
    }
    fn count(&self) -> isize {
        // SAFETY: services is a CFArray we own.
        unsafe { CFArrayGetCount(self.services.0) }
    }
    fn name(&self, i: isize) -> Option<String> {
        // SAFETY: index < count; property copy is +1.
        unsafe {
            let svc = CFArrayGetValueAtIndex(self.services.0, i);
            let k = Cf::str("Product")?;
            let p = Cf::new((self.api.copy_property)(svc, k.0))?;
            cf_string(p.0)
        }
    }
    fn temp(&self, i: isize) -> Option<f32> {
        // SAFETY: index < count; event copy is +1.
        unsafe {
            let svc = CFArrayGetValueAtIndex(self.services.0, i);
            let ev = Cf::new((self.api.copy_event)(svc, HID_TEMPERATURE, 0, 0))?;
            let v = (self.api.float_value)(ev.0, (HID_TEMPERATURE << 16) as i32) as f32;
            (v.is_finite() && v > 0.0 && v < 150.0).then_some(v)
        }
    }
}

// ---- Reader ----------------------------------------------------------------------------------
pub(crate) struct Reader {
    accel: Option<IoObject>,
    pub(crate) gpu_cores: Option<u32>,
    hid: Option<Hid>,
    hid_gpu: Vec<isize>,
    smc: Option<Smc>,
    smc_gpu: Vec<(u32, SmcKeyInfo)>,
    host: MachPort,
    thermal_token: Option<i32>,
}

impl Reader {
    pub(crate) fn open() -> Reader {
        let mut accel = None;
        let mut gpu_cores = None;
        for s in services("IOAccelerator") {
            if accel.is_none() && reg_prop(s, "PerformanceStatistics").is_some() {
                gpu_cores = reg_prop(s, "gpu-core-count").and_then(|p| cf_number_i64(p.0)).and_then(|v| u32::try_from(v).ok());
                accel = Some(s);
            } else {
                // SAFETY: release services we do not keep.
                unsafe { IOObjectRelease(s) };
            }
        }
        let hid = Hid::open();
        let hid_gpu: Vec<isize> = match &hid {
            Some(h) => (0..h.count()).filter(|&i| h.name(i).map(|n| n.to_ascii_uppercase().contains("GPU")).unwrap_or(false)).collect(),
            None => Vec::new(),
        };
        let (smc, smc_gpu) = if hid_gpu.is_empty() {
            let smc = Smc::open();
            let keys = smc.as_ref().map(|s| s.temp_keys(b"Tg")).unwrap_or_default();
            (smc, keys)
        } else { (None, Vec::new()) };
        let name = CString::new("com.apple.system.thermalpressurelevel").ok();
        let mut tok: i32 = 0;
        // SAFETY: valid name; token out-param.
        let thermal_token = name.and_then(|n| (unsafe { notify_register_check(n.as_ptr(), &mut tok) } == 0).then_some(tok));
        // SAFETY: returns this task's host port (send right kept for the process lifetime).
        let host = unsafe { mach_host_self() };
        Reader { accel, gpu_cores, hid, hid_gpu, smc, smc_gpu, host, thermal_token }
    }

    pub(crate) fn gpu_busy(&self) -> Option<f32> {
        let a = self.accel?;
        let stats = reg_prop(a, "PerformanceStatistics")?;
        // SAFETY: type-checked dictionary lookup; value is borrowed.
        let v = unsafe {
            if CFGetTypeID(stats.0) != CFDictionaryGetTypeID() { return None; }
            let k = Cf::str("Device Utilization %")?;
            CFDictionaryGetValue(stats.0, k.0)
        };
        cf_number_i64(v).filter(|v| (0..=100).contains(v)).map(|v| v as f32)
    }

    pub(crate) fn gpu_temp(&self) -> (Option<f32>, Option<String>) {
        if let Some(h) = &self.hid {
            let v: Vec<f32> = self.hid_gpu.iter().filter_map(|&i| h.temp(i)).collect();
            if !v.is_empty() {
                return (Some(v.iter().sum::<f32>() / v.len() as f32), Some(format!("IOHID avg of {} GPU sensors", v.len())));
            }
        }
        if let Some(s) = &self.smc {
            let v: Vec<f32> = self.smc_gpu.iter().filter_map(|&(k, i)| s.read_flt(k, i)).collect();
            if !v.is_empty() {
                return (Some(v.iter().sum::<f32>() / v.len() as f32), Some(format!("SMC avg of {} Tg* keys", v.len())));
            }
        }
        (None, None)
    }

    pub(crate) fn mem_used(&self, page: Option<u64>) -> Option<u64> {
        let page = page?;
        let mut st = VmStats64::default();
        let mut n: u32 = (std::mem::size_of::<VmStats64>() / 4) as u32;
        // SAFETY: buffer is a VmStats64 of n integers; flavor 4 = HOST_VM_INFO64.
        let r = unsafe { host_statistics64(self.host, 4, (&mut st as *mut VmStats64).cast(), &mut n) };
        if r != 0 { return None; }
        let app = (st.internal_page_count as u64).saturating_sub(st.purgeable_count as u64);
        Some((app + st.wire_count as u64 + st.compressor_page_count as u64) * page)
    }

    pub(crate) fn thermal(&self) -> Option<Thermal> {
        let t = self.thermal_token?;
        let mut v: u64 = 0;
        // SAFETY: token from notify_register_check.
        (unsafe { notify_get_state(t, &mut v) } == 0).then_some(v).and_then(Thermal::from_level)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if let Some(a) = self.accel {
            // SAFETY: we kept one reference.
            unsafe { IOObjectRelease(a) };
        }
    }
}

#[repr(C)]
#[derive(Default)]
struct VmStats64 {
    free_count: u32, active_count: u32, inactive_count: u32, wire_count: u32,
    zero_fill_count: u64, reactivations: u64, pageins: u64, pageouts: u64, faults: u64, cow_faults: u64,
    lookups: u64, hits: u64, purges: u64,
    purgeable_count: u32, speculative_count: u32,
    decompressions: u64, compressions: u64, swapins: u64, swapouts: u64,
    compressor_page_count: u32, throttled_count: u32, external_page_count: u32, internal_page_count: u32,
    total_uncompressed_pages_in_compressor: u64,
}
const _: () = assert!(std::mem::size_of::<VmStats64>() == 152);

pub(crate) fn probe() -> Vec<Sensor> {
    let mut out = Vec::new();
    if let Some(h) = Hid::open() {
        for i in 0..h.count() {
            if let (Some(n), Some(t)) = (h.name(i), h.temp(i)) { out.push(Sensor { source: "hid", name: n, celsius: t }); }
        }
    }
    if let Some(s) = Smc::open() {
        for (k, i) in s.temp_keys(b"T") {
            if let Some(t) = s.read_flt(k, i) { out.push(Sensor { source: "smc", name: key_name(k), celsius: t }); }
        }
    }
    let _ = ptr::null::<u8>();
    out
}
