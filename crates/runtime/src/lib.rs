//! Model runtime adapters: the [ModelRuntime] trait, RAM-tier policy, the labelled simulation, and
//! (S3) the local engines in [engines]: MLX (default), llama.cpp and the optional Strata engine, all
//! reached over a local endpoint ([http::Endpoint]: loopback or a Unix socket). No cloud endpoints, ever.
#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod engines;
pub mod http;
pub mod json;
pub mod model_info;

pub use model_info::ModelInfo;

use std::fmt;

/// Unified-memory tier, used to size the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RamTier {
    /// Under 16 GB.
    Small,
    /// 16 GB up to (not including) 32 GB.
    Gb16,
    /// 32 GB or more.
    Gb32Plus,
}

/// Tier from total unified memory in bytes.
pub fn ram_tier(mem_bytes: u64) -> RamTier {
    const GB: u64 = 1 << 30;
    match mem_bytes { b if b >= 32 * GB => RamTier::Gb32Plus, b if b >= 16 * GB => RamTier::Gb16, _ => RamTier::Small }
}

/// A local model choice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelSpec {
    /// MLX model id or local path (proposal; confirmed in S3).
    pub id: &'static str,
    /// Short name for the top bar.
    pub short: &'static str,
    /// Native context length in tokens.
    pub ctx_max: u32,
}

/// Default model per tier: Qwen3.5-4B (MLX 4-bit, S3 A/B winner; renamed with approval S3-RENAME-QWEN35) on 16 GB; MoE only on 32 GB or more.
pub fn default_model(tier: RamTier) -> Option<ModelSpec> {
    match tier {
        RamTier::Small => None,
        RamTier::Gb16 => Some(ModelSpec { id: "mlx-community/Qwen3.5-4B-MLX-4bit", short: "Qwen3.5-4B", ctx_max: 32_768 }),
        RamTier::Gb32Plus => Some(ModelSpec { id: "mlx-community/Qwen3-30B-A3B-4bit", short: "Qwen3-30B-A3B", ctx_max: 32_768 }),
    }
}

/// Runtime statistics shown in INFERENCE & CONTEXT.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuntimeStats {
    /// Current decode speed, tokens per second.
    pub tps: f32,
    /// Peak decode speed this session.
    pub peak_tps: f32,
    /// Context position in tokens.
    pub ctx_pos: u32,
    /// Context limit in tokens.
    pub ctx_max: u32,
    /// Weight bytes resident.
    pub weights_bytes: u64,
    /// KV cache bytes.
    pub kv_bytes: u64,
    /// Activations and runtime overhead bytes.
    pub act_bytes: u64,
    /// Tokens generated this session.
    pub gen_tokens: u64,
    /// Chat turns this session.
    pub turns: u32,
    /// A generation is running.
    pub inferring: bool,
    /// Decode speed history, oldest first.
    pub tps_history: Vec<f32>,
    /// Live engine label ("MLX", "LLAMA.CPP", "STRATA"); None for the simulation or no runtime.
    pub engine: Option<&'static str>,
    /// The loaded model as read from its own files (live engines only; None for the simulation, for no
    /// runtime, or when the files could not be read).
    pub model: Option<ModelInfo>,
}

/// Runtime errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeError {
    /// No model loaded.
    NotLoaded,
    /// Endpoint is not on this machine.
    NotLocal(String),
    /// Not implemented in this stage.
    Unimplemented,
    /// Backend error text.
    Backend(String),
}
impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for RuntimeError {}

/// The model runtime adapter.
pub trait ModelRuntime {
    /// Load a model.
    fn load(&mut self, spec: &ModelSpec) -> Result<(), RuntimeError>;
    /// Generate a reply, streaming text pieces into the sink.
    fn generate(&mut self, prompt: &str, sink: &mut dyn FnMut(&str)) -> Result<(), RuntimeError>;
    /// Current statistics.
    fn stats(&self) -> RuntimeStats;
    /// True when the statistics come from a simulation, not a model (the UI labels them SIM).
    fn simulated(&self) -> bool { false }
    /// True when there is a source of statistics at all (false: the UI shows "--").
    fn available(&self) -> bool { false }
    /// Advance one UI tick (simulations only).
    fn tick(&mut self) {}
    /// Live engine label for the INFERENCE card (replaces SIM), e.g. "MLX".
    fn engine_label(&self) -> Option<&'static str> { None }
}

/// Local-only rule: a runtime endpoint host must be loopback or a Unix socket path.
/// Full URLs are checked by [http::Endpoint::parse].
pub fn is_local_endpoint(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "::1" | "[::1]" | "localhost") || host.starts_with('/')
}

/// S1 stub: no model.
#[derive(Debug, Default)]
pub struct NoModel;

impl ModelRuntime for NoModel {
    fn load(&mut self, _spec: &ModelSpec) -> Result<(), RuntimeError> { Err(RuntimeError::Unimplemented) }
    fn generate(&mut self, _prompt: &str, _sink: &mut dyn FnMut(&str)) -> Result<(), RuntimeError> { Err(RuntimeError::NotLoaded) }
    fn stats(&self) -> RuntimeStats { RuntimeStats::default() }
}

/// SIMULATION source for the INFERENCE card until S3 wires mlx-lm. Every number here is a
/// simulation parameter, shown with SIM labels; none is a measurement. Deterministic by tick.
#[derive(Clone, Debug)]
pub struct SimRuntime {
    tick: u64,
    ctx_max: u32,
}

/// Simulated decode-speed trace, tok/s (shaped like Qwen3-4B 4-bit on an M1; not measured).
pub const SIM_TPS_TRACE: [f32; 24] = [
    22.1, 24.0, 26.3, 27.9, 28.4, 29.6, 30.2, 31.2, 30.4, 28.8, 27.1, 26.0, 25.7, 26.9,
    27.6, 28.1, 27.3, 26.4, 27.0, 27.8, 28.3, 27.9, 27.2, 27.4,
];
/// Simulated session at tick 0: context position, generated tokens, turns.
pub const SIM_START: (u32, u64, u32) = (1184, 198, 3);
/// Simulated resident sizes in MiB: weights, KV cache, activations + runtime.
pub const SIM_MEM_MIB: (u64, u64, u64) = (2355, 288, 612);

impl SimRuntime {
    /// Simulation at tick 0 for a model with this context limit.
    pub fn new(ctx_max: u32) -> Self { SimRuntime { tick: 0, ctx_max } }
    /// Simulation at a given tick.
    pub fn at(ctx_max: u32, tick: u64) -> Self { SimRuntime { tick, ctx_max } }
    /// Current tick.
    pub fn tick_count(&self) -> u64 { self.tick }
}

impl ModelRuntime for SimRuntime {
    fn load(&mut self, _spec: &ModelSpec) -> Result<(), RuntimeError> { Ok(()) }
    fn generate(&mut self, _prompt: &str, _sink: &mut dyn FnMut(&str)) -> Result<(), RuntimeError> { Err(RuntimeError::Unimplemented) }
    fn stats(&self) -> RuntimeStats {
        let n = SIM_TPS_TRACE.len();
        let off = (self.tick % n as u64) as usize;
        let hist: Vec<f32> = (0..n).map(|i| SIM_TPS_TRACE[(i + off) % n]).collect();
        let tps = *hist.last().unwrap_or(&0.0);
        let peak = hist.iter().cloned().fold(0.0, f32::max);
        let step = tps.round() as u64;
        let (ctx0, gen0, turns) = SIM_START;
        let ctx_pos = if self.ctx_max > 0 { ((ctx0 as u64 + step * self.tick) % self.ctx_max as u64) as u32 } else { 0 };
        let mib = |m: u64| m << 20;
        RuntimeStats {
            tps, peak_tps: peak, ctx_pos, ctx_max: self.ctx_max,
            weights_bytes: mib(SIM_MEM_MIB.0), kv_bytes: mib(SIM_MEM_MIB.1), act_bytes: mib(SIM_MEM_MIB.2),
            gen_tokens: gen0 + step * self.tick, turns, inferring: true, tps_history: hist, engine: None, model: None,
        }
    }
    fn simulated(&self) -> bool { true }
    fn available(&self) -> bool { true }
    fn tick(&mut self) { self.tick += 1; }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sim_is_labelled_and_moves() {
        let mut s = SimRuntime::new(32_768);
        assert!(s.simulated() && s.available());
        let a = s.stats();
        assert_eq!((a.tps, a.ctx_pos, a.gen_tokens), (27.4, 1184, 198));
        s.tick();
        let b = s.stats();
        assert_ne!(a.tps_history, b.tps_history);
        assert!(b.gen_tokens > a.gen_tokens);
        assert!(!NoModel.available() && !NoModel.simulated());
    }
    use super::*;
    #[test]
    fn tiers() {
        assert_eq!(ram_tier(16 << 30), RamTier::Gb16);
        assert_eq!(ram_tier(8 << 30), RamTier::Small);
        assert_eq!(ram_tier(64 << 30), RamTier::Gb32Plus);
        assert!(default_model(RamTier::Gb16).unwrap().short.contains("4B"));
    }
    #[test]
    fn local_only() {
        assert!(is_local_endpoint("127.0.0.1"));
        assert!(is_local_endpoint("/tmp/mlx.sock"));
        assert!(!is_local_endpoint("api.openai.com"));
        assert!(!is_local_endpoint("10.77.0.12"));
    }
}
