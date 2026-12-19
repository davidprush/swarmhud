//! Print every temperature sensor and one live snapshot (S2 diagnostics).
use swarmhud_telemetry::{probe, MacTelemetry, Telemetry};
fn main() {
    let t0 = std::time::Instant::now();
    let mut t = MacTelemetry::new();
    let open_ms = t0.elapsed().as_secs_f64() * 1000.0;
    for s in probe() { println!("sensor {} {:<28} {:.2}", s.source, s.name, s.celsius); }
    let t1 = std::time::Instant::now();
    let snap = t.snapshot();
    let snap_ms = t1.elapsed().as_secs_f64() * 1000.0;
    print!("{}", snap.to_record());
    println!("open_ms={open_ms:.1} snapshot_ms={snap_ms:.2}");
}
