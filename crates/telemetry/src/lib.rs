//! Telemetry: honest Apple Silicon readings. Every value is an Option; None means
//! "unavailable" and is shown as "--", never as 0 (plan: "Telemetry that does not map 1:1").
//!
//! Live sources ([MacTelemetry], macOS only, no root):
//! - chip, memory size, page size, macOS version: sysctl
//! - GPU busy %: IOAccelerator "PerformanceStatistics" / "Device Utilization %" (IOKit, public)
//! - GPU core count: IOAccelerator "gpu-core-count"
//! - GPU temperature: average of IOHID temperature services whose name contains "GPU" (private IOHID
//!   API, loaded at runtime); if there are none, average of SMC "Tg*" float keys; else unavailable
//! - memory used: host_statistics64, Activity Monitor formula (app + wired + compressed)
//! - thermal pressure: notify state "com.apple.system.thermalpressurelevel"
//!
//! [RecordedTelemetry] replays a sample recorded from a live reader (golden renders, tests).
#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

use std::fmt::Write as _;

/// Thermal pressure level (replaces NVIDIA P-states).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thermal {
    /// 0 nominal.
    Nominal,
    /// 1 moderate.
    Moderate,
    /// 2 heavy.
    Heavy,
    /// 3 trapping.
    Trapping,
    /// 4 sleeping.
    Sleeping,
}
impl Thermal {
    /// From the notify state value.
    pub fn from_level(v: u64) -> Option<Self> {
        Some(match v { 0 => Thermal::Nominal, 1 => Thermal::Moderate, 2 => Thermal::Heavy, 3 => Thermal::Trapping, 4 => Thermal::Sleeping, _ => return None })
    }
    /// The notify state value.
    pub fn level(self) -> u64 { self as u64 }
    /// Short label for the top bar.
    pub fn short(self) -> &'static str {
        match self { Thermal::Nominal => "NOM", Thermal::Moderate => "MOD", Thermal::Heavy => "HEAVY", Thermal::Trapping => "TRAP", Thermal::Sleeping => "SLEEP" }
    }
    /// Long label.
    pub fn long(self) -> &'static str {
        match self { Thermal::Nominal => "nominal", Thermal::Moderate => "moderate", Thermal::Heavy => "heavy", Thermal::Trapping => "trapping", Thermal::Sleeping => "sleeping" }
    }
}

/// Where a snapshot came from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Origin {
    /// Nothing read.
    #[default]
    Unavailable,
    /// Read now from this Mac.
    Live,
    /// Replayed from a recording made by a live reader (label = where/when).
    Recorded(String),
}

/// One telemetry sample.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// Origin.
    pub origin: Origin,
    /// Chip name, e.g. "Apple M1".
    pub chip: Option<String>,
    /// GPU core count.
    pub gpu_cores: Option<u32>,
    /// Total unified memory, bytes.
    pub mem_total_bytes: Option<u64>,
    /// Used memory (app + wired + compressed), bytes.
    pub mem_used_bytes: Option<u64>,
    /// VM page size, bytes.
    pub page_size: Option<u64>,
    /// GPU temperature, Celsius.
    pub gpu_temp_c: Option<f32>,
    /// Which sensors produced gpu_temp_c.
    pub gpu_temp_src: Option<String>,
    /// GPU busy percentage.
    pub gpu_busy_pct: Option<f32>,
    /// Thermal pressure.
    pub thermal: Option<Thermal>,
    /// macOS product version.
    pub os_version: Option<String>,
    /// CPU architecture.
    pub arch: Option<String>,
}

impl Snapshot {
    /// Serialise as "key=value" lines (the recording format).
    pub fn to_record(&self) -> String {
        let mut s = String::new();
        let mut kv = |k: &str, v: Option<String>| { let _ = writeln!(s, "{k}={}", v.unwrap_or_default()); };
        kv("chip", self.chip.clone());
        kv("gpu_cores", self.gpu_cores.map(|v| v.to_string()));
        kv("mem_total_bytes", self.mem_total_bytes.map(|v| v.to_string()));
        kv("mem_used_bytes", self.mem_used_bytes.map(|v| v.to_string()));
        kv("page_size", self.page_size.map(|v| v.to_string()));
        kv("gpu_temp_c", self.gpu_temp_c.map(|v| format!("{v:.2}")));
        kv("gpu_temp_src", self.gpu_temp_src.clone());
        kv("gpu_busy_pct", self.gpu_busy_pct.map(|v| format!("{v:.1}")));
        kv("thermal_level", self.thermal.map(|t| t.level().to_string()));
        kv("os_version", self.os_version.clone());
        kv("arch", self.arch.clone());
        s
    }

    /// Parse the recording format. Unknown keys are ignored; empty values are None.
    pub fn from_record(text: &str, label: &str) -> Snapshot {
        let mut s = Snapshot { origin: Origin::Recorded(label.to_string()), ..Snapshot::default() };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            if v.is_empty() { continue; }
            match k.trim() {
                "chip" => s.chip = Some(v.into()),
                "gpu_cores" => s.gpu_cores = v.parse().ok(),
                "mem_total_bytes" => s.mem_total_bytes = v.parse().ok(),
                "mem_used_bytes" => s.mem_used_bytes = v.parse().ok(),
                "page_size" => s.page_size = v.parse().ok(),
                "gpu_temp_c" => s.gpu_temp_c = v.parse().ok(),
                "gpu_temp_src" => s.gpu_temp_src = Some(v.into()),
                "gpu_busy_pct" => s.gpu_busy_pct = v.parse().ok(),
                "thermal_level" => s.thermal = v.parse().ok().and_then(Thermal::from_level),
                "os_version" => s.os_version = Some(v.into()),
                "arch" => s.arch = Some(v.into()),
                _ => {}
            }
        }
        s
    }
}

/// A telemetry source.
pub trait Telemetry {
    /// Take a sample. Cheap enough for 1 Hz.
    fn snapshot(&mut self) -> Snapshot;
}

/// Replays a recorded sample.
#[derive(Clone, Debug)]
pub struct RecordedTelemetry(pub Snapshot);
impl Telemetry for RecordedTelemetry {
    fn snapshot(&mut self) -> Snapshot { self.0.clone() }
}

/// Reads nothing (every value unavailable).
#[derive(Clone, Debug, Default)]
pub struct NoTelemetry;
impl Telemetry for NoTelemetry {
    fn snapshot(&mut self) -> Snapshot { Snapshot::default() }
}

/// A raw sensor seen by [probe].
#[derive(Clone, Debug, PartialEq)]
pub struct Sensor {
    /// "hid" or "smc".
    pub source: &'static str,
    /// Sensor name or SMC key.
    pub name: String,
    /// Celsius.
    pub celsius: f32,
}

/// Live reader for this Mac.
pub struct MacTelemetry {
    #[cfg(target_os = "macos")]
    inner: mac::Reader,
    statics: Snapshot,
}

impl std::fmt::Debug for MacTelemetry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("MacTelemetry") }
}

impl MacTelemetry {
    /// Open the readers. Anything that fails to open stays unavailable.
    pub fn new() -> Self {
        let statics = Snapshot {
            origin: Origin::Live,
            chip: sys::string("machdep.cpu.brand_string"),
            mem_total_bytes: sys::u64("hw.memsize"),
            page_size: sys::u64("hw.pagesize"),
            os_version: sys::string("kern.osproductversion"),
            arch: if cfg!(all(target_os = "macos", target_arch = "aarch64")) { Some("arm64".into()) } else { None },
            ..Snapshot::default()
        };
        #[cfg(target_os = "macos")]
        { let inner = mac::Reader::open(); let mut statics = statics; statics.gpu_cores = inner.gpu_cores; MacTelemetry { inner, statics } }
        #[cfg(not(target_os = "macos"))]
        { MacTelemetry { statics: Snapshot { origin: Origin::Unavailable, ..statics } } }
    }
}

impl Default for MacTelemetry {
    fn default() -> Self { Self::new() }
}

impl Telemetry for MacTelemetry {
    fn snapshot(&mut self) -> Snapshot {
        #[allow(unused_mut)]
        let mut s = self.statics.clone();
        #[cfg(target_os = "macos")]
        {
            s.gpu_busy_pct = self.inner.gpu_busy();
            let (t, src) = self.inner.gpu_temp();
            s.gpu_temp_c = t;
            s.gpu_temp_src = src;
            s.mem_used_bytes = self.inner.mem_used(s.page_size);
            s.thermal = self.inner.thermal();
        }
        s
    }
}

/// List every temperature sensor the live readers can see (diagnostics, S2 report).
pub fn probe() -> Vec<Sensor> {
    #[cfg(target_os = "macos")]
    { mac::probe() }
    #[cfg(not(target_os = "macos"))]
    { Vec::new() }
}

#[cfg(target_os = "macos")]
mod sys {
    use std::ffi::CString;
    fn raw(name: &str) -> Option<Vec<u8>> {
        let c = CString::new(name).ok()?;
        let mut len: libc::size_t = 0;
        // SAFETY: valid NUL-terminated name; a null buffer asks for the size only.
        let r = unsafe { libc::sysctlbyname(c.as_ptr(), std::ptr::null_mut(), &mut len, std::ptr::null_mut(), 0) };
        if r != 0 || len == 0 { return None; }
        let mut buf = vec![0u8; len];
        // SAFETY: buf has len bytes; len is passed by pointer.
        let r = unsafe { libc::sysctlbyname(c.as_ptr(), buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) };
        if r != 0 { return None; }
        buf.truncate(len);
        Some(buf)
    }
    pub fn string(name: &str) -> Option<String> {
        let b = raw(name)?;
        let s = String::from_utf8_lossy(&b).trim_end_matches('\0').trim().to_string();
        (!s.is_empty()).then_some(s)
    }
    pub fn u64(name: &str) -> Option<u64> {
        let b = raw(name)?;
        match b.len() {
            8 => Some(u64::from_ne_bytes(b.try_into().ok()?)),
            4 => Some(u32::from_ne_bytes(b.try_into().ok()?) as u64),
            _ => None,
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod sys {
    pub fn string(_name: &str) -> Option<String> { None }
    pub fn u64(_name: &str) -> Option<u64> { None }
}

#[cfg(target_os = "macos")]
mod mac;

/// Free bytes on the internal SSD's data volume (macOS: /System/Volumes/Data; None elsewhere), for
/// engine gating (Strata needs 40 GB or more). None if the volume cannot be read.
pub fn internal_free_bytes() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let c = std::ffi::CString::new("/System/Volumes/Data").ok()?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: c is a valid NUL-terminated path and st is a properly sized out-parameter.
        let r = unsafe { libc::statvfs(c.as_ptr(), &mut st) };
        if r != 0 { return None; }
        #[allow(clippy::unnecessary_cast)]
        Some(st.f_bavail as u64 * st.f_frsize as u64)
    }
    #[cfg(not(target_os = "macos"))]
    { None }
}

/// Local wall-clock hour and minute (0-23, 0-59) of this Mac, for optional chat timestamps (Pass 20).
pub fn local_hm() -> (u8, u8) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as libc::time_t).unwrap_or(0);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: tm is a valid, owned libc::tm; localtime_r writes into it and returns null on failure.
    let r = unsafe { libc::localtime_r(&secs, &mut tm) };
    if r.is_null() { (0, 0) } else { (tm.tm_hour.clamp(0, 23) as u8, tm.tm_min.clamp(0, 59) as u8) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn record_roundtrip() {
        let s = Snapshot { origin: Origin::Live, chip: Some("Apple M1".into()), gpu_cores: Some(8), mem_total_bytes: Some(17_179_869_184),
            mem_used_bytes: Some(6_000_000_000), page_size: Some(16384), gpu_temp_c: None, gpu_temp_src: None, gpu_busy_pct: Some(6.0),
            thermal: Some(Thermal::Nominal), os_version: Some("27.2.1".into()), arch: Some("arm64".into()) };
        let back = Snapshot::from_record(&s.to_record(), "t");
        assert_eq!(back.origin, Origin::Recorded("t".into()));
        assert_eq!(Snapshot { origin: Origin::Live, ..back }, s);
    }
    #[test]
    fn unavailable_is_none_not_zero() {
        let s = NoTelemetry.snapshot();
        assert_eq!(s.gpu_temp_c, None);
        assert_eq!(s.gpu_busy_pct, None);
        assert_eq!(s.mem_used_bytes, None);
        assert_eq!(Snapshot::from_record("gpu_temp_c=\n", "x").gpu_temp_c, None);
    }
    #[test]
    fn live_reader_is_honest() {
        let s = MacTelemetry::new().snapshot();
        if cfg!(target_os = "macos") {
            assert_eq!(s.origin, Origin::Live);
            assert!(s.chip.as_deref().unwrap_or("").starts_with("Apple"), "chip {:?}", s.chip);
            let total = s.mem_total_bytes.unwrap_or(0);
            assert!(total >= 8 << 30);
            if let Some(u) = s.mem_used_bytes { assert!(u > 0 && u < total, "used {u} of {total}"); }
            if let Some(b) = s.gpu_busy_pct { assert!((0.0..=100.0).contains(&b)); }
            if let Some(t) = s.gpu_temp_c { assert!((5.0..=120.0).contains(&t), "temp {t}"); }
        } else {
            assert_eq!(s.origin, Origin::Unavailable);
            assert_eq!(s.chip, None);
            assert_eq!(s.gpu_busy_pct, None);
        }
    }
    #[test]
    fn thermal_levels() {
        assert_eq!(Thermal::from_level(0), Some(Thermal::Nominal));
        assert_eq!(Thermal::from_level(2).map(|t| t.short()), Some("HEAVY"));
        assert_eq!(Thermal::from_level(9), None);
    }
}

