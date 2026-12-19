//! S10a: advisory model fit for SwarmHUD's own models.
//!
//! Inspired by the idea of llmfit (MIT) - estimate whether a local model fits a Mac - but written from scratch for
//! SwarmHUD: no llmfit code or dependency, no network, no download catalog. It only knows the models SwarmHUD runs:
//!
//! * `mlx-community/Qwen3.5-4B-MLX-4bit` (the locked S3 default),
//! * `mlx-community/Qwen3.5-9B-4bit` (opt-in, SWARMHUD_MODEL_9B=1),
//! * the llama.cpp GGUF quants (Qwen3.5-4B IQ4_XS, benchmarked in S3; Qwen3.5-9B IQ4_XS, estimate only),
//! * Strata (only listed when it is enabled on the node).
//!
//! Estimates are calibrated on SwarmHUD's own S3 run on BotMachine (docs/S3_BENCH_M1_REPORT.md, MacBook Air M1,
//! 16 GB) and the models' own files/configs on BotMachine. Speeds are reported only when SwarmHUD measured them on the
//! same chip and memory size; everything else is "not measured" (no bandwidth-based guesses are ever shown).
//!
//! The module is advice only: it takes the node's settings by shared reference and never changes the default model,
//! the 32K context cap, the prompt cache or any locked S3 setting. The 9B stays opt-in even when it FITS.

use std::fmt::Write as _;

/// The locked S3 default model.
pub const DEFAULT_MODEL: &str = "mlx-community/Qwen3.5-4B-MLX-4bit";
/// The opt-in 9B model (MLX).
pub const OPT_IN_9B_MLX: &str = "mlx-community/Qwen3.5-9B-4bit";
/// llama.cpp Qwen3.5-4B quant measured in S3.
pub const LLAMA_4B_IQ4XS: &str = "unsloth/Qwen3.5-4B-MTP-GGUF:IQ4_XS";
/// llama.cpp Qwen3.5-9B quant (estimate only; not on BotMachine, not measured).
pub const LLAMA_9B_IQ4XS: &str = "unsloth/Qwen3.5-9B-GGUF:IQ4_XS";
/// Strata heavy engine (SSD expert streaming).
pub const STRATA: &str = "strata";
/// The locked context cap; the fit is always judged at this size.
pub const CTX_CAP: u32 = 32_768;
/// Context sizes checked for "largest context that fits".
pub const CTX_STEPS: [u32; 4] = [4_096, 8_192, 16_384, 32_768];
/// Strata minimum unified memory (same rule as swarmhud-runtime STRATA_MIN_RAM_GB).
pub const STRATA_MIN_RAM_GB: u64 = 24;

const GIB: f64 = 1_073_741_824.0;
const MIB: u64 = 1_048_576;

/// Engine of a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine { Mlx, LlamaCpp, Strata }
impl Engine {
    /// Short label.
    pub fn label(self) -> &'static str { match self { Engine::Mlx => "mlx", Engine::LlamaCpp => "llamacpp", Engine::Strata => "strata" } }
}

/// Fit level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FitLevel {
    /// Working set plus cache headroom fits the GPU memory budget.
    Fits,
    /// Working set fits, but the cache headroom or the free memory right now does not.
    Tight,
    /// Working set does not fit the GPU memory budget.
    NoFit,
}
impl FitLevel {
    /// Status text.
    pub fn as_str(self) -> &'static str { match self { FitLevel::Fits => "FITS", FitLevel::Tight => "TIGHT", FitLevel::NoFit => "NO FIT" } }
}

/// A speed SwarmHUD measured itself (decode tok/s at a context size, on one chip and memory size).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeasuredSpeed {
    /// Chip name as telemetry reports it.
    pub chip: &'static str,
    /// Unified memory, GB.
    pub mem_gb: u64,
    /// Context size the decode speed was measured at.
    pub ctx: u32,
    /// Decode tok/s.
    pub decode_tok_s: f32,
    /// Where the number comes from.
    pub source: &'static str,
}

/// One known model and its memory model.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelSpec {
    /// Model id.
    pub id: &'static str,
    /// Engine.
    pub engine: Engine,
    /// Opt-in only (never the default).
    pub opt_in: bool,
    /// Weights bytes (file size on BotMachine, or an estimate; see weights_source).
    pub weights_bytes: u64,
    /// Where weights_bytes comes from.
    pub weights_source: &'static str,
    /// Bytes per context token (KV cache plus per-token runtime scratch).
    pub per_token_bytes: u64,
    /// Fixed runtime overhead bytes.
    pub overhead_bytes: u64,
    /// Extra peak bytes per context token from the engine's prompt cache (headroom).
    pub cache_per_token_bytes: u64,
    /// Fixed extra peak bytes from the engine's prompt cache (headroom).
    pub cache_fixed_bytes: u64,
    /// How the numbers were calibrated.
    pub calibration: &'static str,
    /// Speeds SwarmHUD measured (empty = not measured).
    pub measured: &'static [MeasuredSpeed],
}

impl ModelSpec {
    /// Working-set estimate at ctx tokens, bytes (None = not estimated, Strata).
    pub fn working_bytes(&self, ctx: u32) -> Option<u64> {
        if self.engine == Engine::Strata { return None; }
        Some(self.weights_bytes + self.overhead_bytes + self.per_token_bytes * u64::from(ctx))
    }
    /// Peak estimate (working set plus prompt-cache headroom) at ctx tokens, bytes.
    pub fn peak_bytes(&self, ctx: u32) -> Option<u64> {
        self.working_bytes(ctx).map(|w| w + self.cache_fixed_bytes + self.cache_per_token_bytes * u64::from(ctx))
    }
}

const S3: &str = "docs/S3_BENCH_M1_REPORT.md (BotMachine, MacBook Air M1 16 GB, Dec 17 2026)";
static MLX_4B_MEASURED: [MeasuredSpeed; 2] = [
    MeasuredSpeed { chip: "Apple M1", mem_gb: 16, ctx: 4_096, decode_tok_s: 18.01, source: S3 },
    MeasuredSpeed { chip: "Apple M1", mem_gb: 16, ctx: 32_768, decode_tok_s: 14.11, source: S3 },
];
static LLAMA_4B_MEASURED: [MeasuredSpeed; 2] = [
    MeasuredSpeed { chip: "Apple M1", mem_gb: 16, ctx: 4_096, decode_tok_s: 17.07, source: S3 },
    MeasuredSpeed { chip: "Apple M1", mem_gb: 16, ctx: 32_768, decode_tok_s: 10.75, source: S3 },
];

// Calibration (all from SwarmHUD's own data):
// * Qwen3.5-4B and -9B both have 8 full-attention layers (of 32), 4 KV heads, head_dim 256 (config.json), so the
//   BF16 KV cache is 2 * 8 * 4 * 256 * 2 = 32,768 B/token; q4_0 KV (llama.cpp -ctk/-ctv q4_0) is 4.5/16 of that.
// * MLX 4B per-token growth: S3 peak sys used 4K -> 32K grew 2,491.5 MiB over 28,672 tokens = 91,118 B/token
//   (KV plus scratch). For the 9B the scratch part (91,118 - 32,768) is scaled by hidden size 4096/2560.
// * MLX 4B fixed overhead: 10-min sustained footprint 4,678 MiB at ~1,280 tokens, minus weights (3,034,300,695 B)
//   and 1,280 * 91,118 B = 1,754,306,793 B.
// * MLX prompt-cache headroom: measured 32K peak footprint 10,240 MiB (LRU prompt cache on) minus the working-set
//   estimate at 32K = 2,963,056,128 B, i.e. 90,425 B/token.
// * llama.cpp 4B: 32K footprint 3,158 MiB plus the mmapped GGUF (2,642,012,480 B) = 5,953,415,488 B total; overhead
//   is that minus weights and q4_0 KV. Prompt-cache headroom: llama-server's default --cache-ram 8192 MiB (the S3
//   supplemental 10-min run grew ~160 MB/request into 3,459.62 MB of swap).
const MLX4_PER_TOKEN: u64 = 91_118;
const MLX9_PER_TOKEN: u64 = 32_768 + (91_118 - 32_768) * 4_096 / 2_560;
const MLX_OVERHEAD: u64 = 1_754_306_793;
const MLX_CACHE_PER_TOKEN: u64 = 90_425;
const Q4_KV_PER_TOKEN: u64 = 32_768 * 45 / 160;
const LLAMA4_WEIGHTS: u64 = 2_642_012_480;
const LLAMA_OVERHEAD: u64 = 5_953_415_488 - LLAMA4_WEIGHTS - Q4_KV_PER_TOKEN * 32_768;
const LLAMA_CACHE_RAM: u64 = 8_192 * MIB;

/// SwarmHUD's known models. Strata is listed only when enabled.
pub fn catalog(strata_enabled: bool) -> Vec<ModelSpec> {
    let mut v = vec![
        ModelSpec { id: DEFAULT_MODEL, engine: Engine::Mlx, opt_in: false, weights_bytes: 3_034_300_695,
            weights_source: "model.safetensors size on BotMachine", per_token_bytes: MLX4_PER_TOKEN, overhead_bytes: MLX_OVERHEAD,
            cache_per_token_bytes: MLX_CACHE_PER_TOKEN, cache_fixed_bytes: 0,
            calibration: "S3 M1: sustained footprint 4,678 MiB, 4K->32K growth 2,491.5 MiB, 32K peak footprint 10,240 MiB", measured: &MLX_4B_MEASURED },
        ModelSpec { id: OPT_IN_9B_MLX, engine: Engine::Mlx, opt_in: true, weights_bytes: 5_349_771_222 + 600_449_850,
            weights_source: "model-0000{1,2}-of-00002.safetensors sizes on BotMachine", per_token_bytes: MLX9_PER_TOKEN, overhead_bytes: MLX_OVERHEAD,
            cache_per_token_bytes: MLX_CACHE_PER_TOKEN, cache_fixed_bytes: 0,
            calibration: "estimate: 4B MLX calibration, same KV geometry, scratch scaled by hidden size; not benchmarked", measured: &[] },
        ModelSpec { id: LLAMA_4B_IQ4XS, engine: Engine::LlamaCpp, opt_in: false, weights_bytes: LLAMA4_WEIGHTS,
            weights_source: "Qwen3.5-4B-IQ4_XS.gguf size on BotMachine", per_token_bytes: Q4_KV_PER_TOKEN, overhead_bytes: LLAMA_OVERHEAD,
            cache_per_token_bytes: 0, cache_fixed_bytes: LLAMA_CACHE_RAM,
            calibration: "S3 M1: 32K footprint 3,158 MiB + mmapped GGUF; --cache-ram 8192 MiB default as headroom", measured: &LLAMA_4B_MEASURED },
        ModelSpec { id: LLAMA_9B_IQ4XS, engine: Engine::LlamaCpp, opt_in: true, weights_bytes: LLAMA4_WEIGHTS * 5_950_221_072 / 3_034_300_695,
            weights_source: "estimate: 4B IQ4_XS size scaled by the MLX 9B/4B weights ratio (no 9B GGUF on BotMachine)", per_token_bytes: Q4_KV_PER_TOKEN,
            overhead_bytes: LLAMA_OVERHEAD, cache_per_token_bytes: 0, cache_fixed_bytes: LLAMA_CACHE_RAM,
            calibration: "estimate: 4B llama.cpp calibration, same KV geometry; not benchmarked", measured: &[] },
    ];
    if strata_enabled {
        v.push(ModelSpec { id: STRATA, engine: Engine::Strata, opt_in: true, weights_bytes: 0, weights_source: "SSD expert streaming (not estimated)",
            per_token_bytes: 0, overhead_bytes: 0, cache_per_token_bytes: 0, cache_fixed_bytes: 0,
            calibration: "rule only: needs 24 GB or more (swarmhud-runtime STRATA_MIN_RAM_GB); not benchmarked", measured: &[] });
    }
    v
}

/// Hardware inputs (same shape as the S2 telemetry readings).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HwInputs {
    /// Chip name, e.g. "Apple M1".
    pub chip: Option<String>,
    /// Total unified memory, bytes.
    pub mem_total_bytes: u64,
    /// Free/available memory right now, bytes (None = unknown).
    pub mem_available_bytes: Option<u64>,
    /// GPU wired limit (iogpu.wired_limit_mb), bytes; None or 0 = macOS default.
    pub gpu_wired_limit_bytes: Option<u64>,
}

impl HwInputs {
    /// From an S2 telemetry snapshot (available = total - used) and an optional wired limit.
    pub fn from_snapshot(s: &swarmhud_telemetry::Snapshot, gpu_wired_limit_bytes: Option<u64>) -> HwInputs {
        let total = s.mem_total_bytes.unwrap_or(0);
        HwInputs { chip: s.chip.clone(), mem_total_bytes: total,
            mem_available_bytes: s.mem_used_bytes.map(|u| total.saturating_sub(u)), gpu_wired_limit_bytes }
    }
    /// GPU memory budget: the wired limit if set, else the macOS default (2/3 of RAM up to 36 GB, 3/4 above).
    pub fn budget_bytes(&self) -> u64 {
        match self.gpu_wired_limit_bytes { Some(b) if b > 0 => b.min(self.mem_total_bytes), _ => default_wired_limit(self.mem_total_bytes) }
    }
    /// Unified memory in whole GB (rounded).
    pub fn mem_gb(&self) -> u64 { ((self.mem_total_bytes as f64) / GIB).round() as u64 }
}

/// macOS default GPU wired limit for a RAM size.
pub fn default_wired_limit(total: u64) -> u64 {
    if total <= 36 * (1 << 30) { total / 3 * 2 } else { total / 4 * 3 }
}

/// Node settings the fit reads (never writes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FitConfig {
    /// Model the node runs now.
    pub current_model: String,
    /// The node's stored default model (stays the S3 default unless the user changed it).
    pub default_model: String,
    /// Context cap.
    pub ctx_cap: u32,
    /// SWARMHUD_MODEL_9B=1 on this node.
    pub model_9b_opt_in: bool,
    /// Strata enabled on this node.
    pub strata_enabled: bool,
}
impl Default for FitConfig {
    fn default() -> Self {
        FitConfig { current_model: DEFAULT_MODEL.into(), default_model: DEFAULT_MODEL.into(), ctx_cap: CTX_CAP, model_9b_opt_in: false, strata_enabled: false }
    }
}

/// Fit of one model on one node.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelFit {
    /// Model id.
    pub model: &'static str,
    /// Engine.
    pub engine: Engine,
    /// Opt-in model.
    pub opt_in: bool,
    /// Fit at the 32K cap.
    pub level: FitLevel,
    /// Working-set estimate at 32K, GB (None = not estimated).
    pub est_gb_32k: Option<f64>,
    /// Peak estimate with prompt-cache headroom at 32K, GB.
    pub peak_gb_32k: Option<f64>,
    /// Largest context in CTX_STEPS that is FITS or TIGHT (None = none).
    pub largest_ctx: Option<u32>,
    /// Decode speeds SwarmHUD measured on this chip and memory size (empty = "not measured").
    pub measured: Vec<(u32, f32)>,
    /// One-line advice.
    pub advice: String,
    /// Where the weights size comes from.
    pub weights_source: &'static str,
    /// How the memory estimate was calibrated.
    pub calibration: &'static str,
}

/// Label on every memory figure: all of them are estimates (calibrated on SwarmHUD's own S3 numbers where noted).
pub const MEMORY_SOURCE: &str = "estimate";
/// Speed label when SwarmHUD has a measurement on this chip and memory size.
pub const SPEED_MEASURED: &str = "measured";
/// Speed label otherwise.
pub const SPEED_NOT_MEASURED: &str = "not measured";
/// Where measured speeds come from.
pub const SPEED_SOURCE: &str = S3;

/// Per-node fit report (goes into the node's signed /swarm/status JSON).
#[derive(Clone, Debug, PartialEq)]
pub struct NodeFitReport {
    /// Host name (lowercase).
    pub host: String,
    /// Chip.
    pub chip: Option<String>,
    /// Unified memory GB.
    pub mem_gb: u64,
    /// GPU budget GB.
    pub budget_gb: f64,
    /// Available memory GB right now.
    pub available_gb: Option<f64>,
    /// Current model.
    pub current_model: String,
    /// Stored default model.
    pub default_model: String,
    /// Current model is the S3 default.
    pub current_is_s3_default: bool,
    /// Context cap the fit was judged at.
    pub ctx_cap: u32,
    /// Per-model fits.
    pub models: Vec<ModelFit>,
}

fn level_at(spec: &ModelSpec, hw: &HwInputs, ctx: u32) -> FitLevel {
    let budget = hw.budget_bytes();
    match (spec.working_bytes(ctx), spec.peak_bytes(ctx)) {
        (Some(w), Some(p)) => {
            if w > budget { FitLevel::NoFit }
            else if p > budget || hw.mem_available_bytes.is_some_and(|a| w > a) { FitLevel::Tight }
            else { FitLevel::Fits }
        }
        _ => {
            let gb = hw.mem_gb();
            if gb < STRATA_MIN_RAM_GB { FitLevel::NoFit } else if gb < 36 { FitLevel::Tight } else { FitLevel::Fits }
        }
    }
}

/// Assess every known model on one node. Advice only: cfg is read, never changed.
pub fn assess(host: &str, hw: &HwInputs, cfg: &FitConfig) -> NodeFitReport {
    let cap = cfg.ctx_cap.min(CTX_CAP);
    let models = catalog(cfg.strata_enabled).iter().map(|s| {
        let level = level_at(s, hw, cap);
        let largest = CTX_STEPS.iter().copied().filter(|c| *c <= cap && level_at(s, hw, *c) != FitLevel::NoFit).max();
        let measured: Vec<(u32, f32)> = s.measured.iter()
            .filter(|m| hw.chip.as_deref() == Some(m.chip) && hw.mem_gb() == m.mem_gb).map(|m| (m.ctx, m.decode_tok_s)).collect();
        let mut advice = match level {
            FitLevel::Fits => "fits at 32K".to_string(),
            FitLevel::Tight => "tight at 32K: may swap under load".to_string(),
            FitLevel::NoFit => match largest { Some(c) => format!("no fit at 32K; up to {}K", c / 1024), None => "no fit".to_string() },
        };
        if s.id == DEFAULT_MODEL { advice.push_str("; S3 default"); }
        if s.opt_in {
            let on = (s.id == OPT_IN_9B_MLX && cfg.model_9b_opt_in) || (s.engine == Engine::Strata && cfg.strata_enabled);
            advice.push_str(if on { "; opt-in (enabled)" } else { "; opt-in only, not enabled" });
        }
        if s.engine == Engine::LlamaCpp { advice.push_str("; --cache-ram can grow ~160 MB/request"); }
        ModelFit { model: s.id, engine: s.engine, opt_in: s.opt_in, level,
            est_gb_32k: s.working_bytes(cap).map(|b| b as f64 / GIB), peak_gb_32k: s.peak_bytes(cap).map(|b| b as f64 / GIB),
            largest_ctx: largest, measured, advice, weights_source: s.weights_source, calibration: s.calibration }
    }).collect();
    NodeFitReport { host: host.to_ascii_lowercase(), chip: hw.chip.clone(), mem_gb: hw.mem_gb(), budget_gb: hw.budget_bytes() as f64 / GIB,
        available_gb: hw.mem_available_bytes.map(|a| a as f64 / GIB), current_model: cfg.current_model.clone(),
        default_model: cfg.default_model.clone(), current_is_s3_default: cfg.current_model == DEFAULT_MODEL, ctx_cap: cap, models }
}

/// JSON string literal.
pub fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""), '\\' => o.push_str("\\\\"), '\n' => o.push_str("\\n"), '\r' => o.push_str("\\r"), '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => { let _ = write!(o, "\\u{:04x}", c as u32); }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}
fn gb(v: Option<f64>, none: &str) -> String { match v { Some(x) => format!("{x:.2}"), None => json_str(none) } }

impl ModelFit {
    /// The measured decode speed at 32K (or the largest measured context), if any.
    pub fn measured_tok_s(&self) -> Option<f32> { self.measured.iter().max_by_key(|m| m.0).map(|m| m.1) }
    /// "measured" or "not measured".
    pub fn speed_status(&self) -> &'static str { if self.measured.is_empty() { SPEED_NOT_MEASURED } else { SPEED_MEASURED } }
    /// JSON object.
    pub fn to_json(&self) -> String {
        let measured = if self.measured.is_empty() { json_str("not measured") } else {
            format!("{{{}}}", self.measured.iter().map(|(c, t)| format!("\"{}k\":{t:.2}", c / 1024)).collect::<Vec<_>>().join(","))
        };
        format!("{{\"model\":{},\"engine\":{},\"opt_in\":{},\"fit\":{},\"fit_basis\":\"estimate\",\"est_gb_32k\":{},\"peak_gb_32k\":{},\"memory_source\":{},\"kv_cache_source\":\"estimate\",\"weights_source\":{},\"memory_calibration\":{},\"largest_ctx\":{},\"measured_tok_s\":{},\"speed_status\":{},\"speed_source\":{},\"advice\":{}}}",
            json_str(self.model), json_str(self.engine.label()), self.opt_in, json_str(self.level.as_str()),
            gb(self.est_gb_32k, "not estimated"), gb(self.peak_gb_32k, "not estimated"),
            json_str(if self.est_gb_32k.is_some() { MEMORY_SOURCE } else { "not estimated" }), json_str(self.weights_source), json_str(self.calibration),
            self.largest_ctx.map(|c| c.to_string()).unwrap_or_else(|| "null".into()), measured, json_str(self.speed_status()),
            json_str(if self.measured.is_empty() { "none" } else { SPEED_SOURCE }), json_str(&self.advice))
    }
}

impl NodeFitReport {
    /// JSON object for the node's signed status.
    pub fn to_json(&self) -> String {
        format!("{{\"host\":{},\"chip\":{},\"mem_gb\":{},\"budget_gb\":{:.2},\"available_gb\":{},\"current_model\":{},\"default_model\":{},\"current_is_s3_default\":{},\"ctx_cap\":{},\"advisory_only\":true,\"memory_figures\":\"estimate\",\"speeds\":\"measured by SwarmHUD on this chip and memory size, otherwise not measured\",\"models\":[{}]}}",
            json_str(&self.host), self.chip.as_deref().map(json_str).unwrap_or_else(|| "null".into()), self.mem_gb, self.budget_gb,
            gb(self.available_gb, "unknown"), json_str(&self.current_model), json_str(&self.default_model), self.current_is_s3_default,
            self.ctx_cap, self.models.iter().map(ModelFit::to_json).collect::<Vec<_>>().join(","))
    }
    /// Fit of one model.
    pub fn model(&self, id: &str) -> Option<&ModelFit> { self.models.iter().find(|m| m.model == id) }
}

/// One cell of the swarm nodes x models view.
#[derive(Clone, Debug, PartialEq)]
pub struct MatrixCell {
    /// Fit level.
    pub level: FitLevel,
    /// Measured decode tok/s at the largest measured context (None = "not measured").
    pub measured_tok_s: Option<f32>,
}

/// Swarm nodes x models view.
#[derive(Clone, Debug, PartialEq)]
pub struct SwarmFitMatrix {
    /// Host names (rows).
    pub nodes: Vec<String>,
    /// Model ids (columns: union over nodes, catalog order).
    pub models: Vec<&'static str>,
    /// `cells[row][col]`; None when the node does not list the model (e.g. Strata off there).
    pub cells: Vec<Vec<Option<MatrixCell>>>,
    /// Per row: the node's current model is the S3 default.
    pub on_default: Vec<bool>,
}

impl SwarmFitMatrix {
    /// Build from node reports (sorted by host).
    pub fn build(reports: &[NodeFitReport]) -> SwarmFitMatrix {
        let mut rs: Vec<&NodeFitReport> = reports.iter().collect();
        rs.sort_by(|a, b| a.host.cmp(&b.host));
        let mut models: Vec<&'static str> = Vec::new();
        for s in catalog(true) { if rs.iter().any(|r| r.model(s.id).is_some()) { models.push(s.id); } }
        let cells = rs.iter().map(|r| models.iter().map(|m| r.model(m).map(|f| MatrixCell { level: f.level, measured_tok_s: f.measured_tok_s() })).collect()).collect();
        SwarmFitMatrix { nodes: rs.iter().map(|r| r.host.clone()).collect(), models, cells, on_default: rs.iter().map(|r| r.current_is_s3_default).collect() }
    }
    /// JSON object.
    pub fn to_json(&self) -> String {
        let rows: Vec<String> = self.nodes.iter().enumerate().map(|(i, n)| {
            let cells: Vec<String> = self.cells[i].iter().map(|c| match c {
                Some(c) => format!("{{\"fit\":{},\"fit_basis\":\"estimate\",\"memory_source\":\"estimate\",\"measured_tok_s\":{},\"speed_status\":{}}}", json_str(c.level.as_str()),
                    c.measured_tok_s.map(|t| format!("{t:.2}")).unwrap_or_else(|| json_str(SPEED_NOT_MEASURED)),
                    json_str(if c.measured_tok_s.is_some() { SPEED_MEASURED } else { SPEED_NOT_MEASURED })),
                None => "null".into(),
            }).collect();
            format!("{{\"node\":{},\"on_s3_default\":{},\"cells\":[{}]}}", json_str(n), self.on_default[i], cells.join(","))
        }).collect();
        format!("{{\"advisory_only\":true,\"memory_figures\":\"estimate\",\"models\":[{}],\"rows\":[{}]}}", self.models.iter().map(|m| json_str(m)).collect::<Vec<_>>().join(","), rows.join(","))
    }
}

fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = s.find(start)? + start.len();
    let j = s[i..].find(end)? + i;
    Some(&s[i..j])
}

type ParsedRow = (String, bool, Vec<(&'static str, MatrixCell)>);

impl SwarmFitMatrix {
    /// Build from the NodeFitReport JSON objects peers sent (their signed status / fit reads). Unknown models are ignored.
    pub fn from_report_jsons(reports: &[String]) -> Option<SwarmFitMatrix> {
        let mut rows: Vec<ParsedRow> = Vec::new();
        let ids: Vec<&'static str> = catalog(true).iter().map(|s| s.id).collect();
        for r in reports {
            let host = between(r, "\"host\":\"", "\"")?.to_string();
            let on_default = r.contains("\"current_is_s3_default\":true");
            let mut cells = Vec::new();
            for seg in r.split("{\"model\":\"").skip(1) {
                let id = between(seg, "", "\"")?;
                let Some(sid) = ids.iter().copied().find(|x| *x == id) else { continue };
                let level = match between(seg, "\"fit\":\"", "\"")? { "FITS" => FitLevel::Fits, "TIGHT" => FitLevel::Tight, "NO FIT" => FitLevel::NoFit, _ => return None };
                let m = between(seg, "\"measured_tok_s\":", ",\"speed_status\"")?;
                let measured_tok_s = if m.starts_with('{') {
                    m.trim_matches(|c| c == '{' || c == '}').split(',').filter_map(|kv| { let (k, v) = kv.split_once(':')?; Some((k.trim_matches('"').trim_end_matches('k').parse::<u32>().ok()?, v.parse::<f32>().ok()?)) }).max_by_key(|x| x.0).map(|x| x.1)
                } else { None };
                cells.push((sid, MatrixCell { level, measured_tok_s }));
            }
            rows.push((host, on_default, cells));
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        let models: Vec<&'static str> = ids.into_iter().filter(|id| rows.iter().any(|r| r.2.iter().any(|c| c.0 == *id))).collect();
        Some(SwarmFitMatrix {
            nodes: rows.iter().map(|r| r.0.clone()).collect(),
            cells: rows.iter().map(|r| models.iter().map(|m| r.2.iter().find(|c| c.0 == *m).map(|c| c.1.clone())).collect()).collect(),
            on_default: rows.iter().map(|r| r.1).collect(),
            models,
        })
    }
}
