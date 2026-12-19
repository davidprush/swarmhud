//! S3 engines behind [ModelRuntime]: MLX (default, mlx-lm server), llama.cpp (llama-server) and the
//! optional Strata heavy engine. All three speak the OpenAI-compatible chat API on a LOCAL endpoint
//! only (see [crate::http::Endpoint]). Every number in [RuntimeStats] from these engines is measured
//! from the stream (or taken from the server's own timings), never simulated.

use crate::http::{request, Endpoint};
use crate::json::{quote, Json};
use crate::model_info::{arg_model, gguf_info, hf_snapshot_dir, hub_roots, llama_kv_type, mlx_dir_info, process, ModelInfo};
use crate::{ModelRuntime, ModelSpec, RuntimeError, RuntimeStats};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Which engine serves the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineKind {
    /// mlx-lm server (default).
    Mlx,
    /// llama.cpp llama-server (GGUF, I-quants, 4-bit KV cache).
    LlamaCpp,
    /// Strata (optional heavy engine, SSD expert streaming; 24 GB RAM or more).
    Strata,
}

impl EngineKind {
    /// Parse a CLI/config name.
    pub fn parse(s: &str) -> Option<EngineKind> {
        match s.to_ascii_lowercase().as_str() { "mlx" => Some(Self::Mlx), "llamacpp" | "llama.cpp" | "llama" => Some(Self::LlamaCpp), "strata" => Some(Self::Strata), _ => None }
    }
    /// Label shown in the INFERENCE card instead of SIM when the engine is live.
    pub fn label(self) -> &'static str { match self { Self::Mlx => "MLX", Self::LlamaCpp => "LLAMA.CPP", Self::Strata => "STRATA" } }
    /// Default local endpoint (SwarmHUD's own HTTP port 8080 is avoided; Strata is started with --port 18432).
    pub fn default_url(self) -> &'static str {
        match self { Self::Mlx => "http://127.0.0.1:18430", Self::LlamaCpp => "http://127.0.0.1:18431", Self::Strata => "http://127.0.0.1:18432" }
    }
    /// Speed class shown in docs/UI. Strata's figure is the upstream report, not a SwarmHUD measurement.
    pub fn speed_class(self) -> &'static str {
        match self { Self::Strata => "heavy: ~7-9 tok/s (upstream figure; not yet measured at 24 GB)", _ => "measured" }
    }
}

/// Minimum unified memory for Strata, GB.
pub const STRATA_MIN_RAM_GB: u64 = 24;
/// Minimum free space on the internal SSD before Strata may be enabled, GB.
pub const STRATA_MIN_FREE_SSD_GB: u64 = 40;
/// Recommended free space for Strata (packs plus the experts copy), GB.
pub const STRATA_RECOMMENDED_FREE_SSD_GB: u64 = 80;

/// Default system prompt (node config: SWARMHUD_SYSTEM_PROMPT replaces it; an empty value sends none).
/// Short and factual so a small local model describes SwarmHUD correctly.
pub const DEFAULT_SYSTEM_PROMPT: &str = "You are the assistant on a SwarmHUD node. Facts: SwarmHUD is a swarm terminal HUD \
for Apple Silicon Macs. A SwarmHUD node is one Mac in the swarm: it runs its own local model through MLX or llama.cpp and \
has one role, Doctor (diagnoses a fault and writes the fix), Witness (independently verifies the fix) or Owner (runs the \
faulty component and accepts the fix). Nodes link over Thunderbolt Bridge first, then Ethernet, then Wi-Fi, and every \
message between nodes is HMAC-signed. Fixes are tested in a sandboxed WASM A/B repair slot before they are hot-swapped \
in. There is no cloud: models, prompts and data stay on the Macs. Answer in at most three short sentences with plain \
punctuation and no repetition; if you do not know something, say so.";

/// The opt-in larger model for 16 GB nodes (MLX). Off by default (node config SWARMHUD_MODEL_9B=1).
pub const OPT_IN_9B_MLX_REPO: &str = "mlx-community/Qwen3.5-9B-4bit";

/// Engine part of the node configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct EngineConfig {
    /// Selected engine.
    pub kind: EngineKind,
    /// Local endpoint URL.
    pub url: String,
    /// Model name sent in requests (servers may ignore it).
    pub model: String,
    /// Strata is OFF unless this is set.
    pub strata_enabled: bool,
    /// Passed to Strata as STRATA_METAL_ARENA_GB.
    pub strata_metal_arena_gb: Option<f32>,
    /// Passed to Strata as STRATA_METAL_KEEP_FREE_GB.
    pub strata_metal_keep_free_gb: Option<f32>,
    /// System prompt sent with every chat (empty: none).
    pub system_prompt: String,
    /// Opt in to the 9B model on 16 GB nodes (MLX). Off by default.
    pub model_9b: bool,
}

impl EngineConfig {
    /// Defaults for an engine.
    pub fn new(kind: EngineKind) -> Self {
        EngineConfig { kind, url: kind.default_url().into(), model: String::new(), strata_enabled: false, strata_metal_arena_gb: None, strata_metal_keep_free_gb: None,
            system_prompt: DEFAULT_SYSTEM_PROMPT.to_string(), model_9b: false }
    }
    /// Model name to request from an MLX server on a node with mem_bytes of RAM: an explicit model wins;
    /// the 9B only when opted in and the node has 16 GB or more; otherwise the model the server was started
    /// with ("default_model" in mlx_lm.server).
    pub fn mlx_model(&self, mem_bytes: Option<u64>) -> String {
        if !self.model.is_empty() { return self.model.clone(); }
        if self.model_9b && mem_bytes.is_some_and(|b| b >= 16 << 30) { return OPT_IN_9B_MLX_REPO.to_string(); }
        "default_model".to_string()
    }
    /// From a variable lookup (environment in the app): SWARMHUD_ENGINE, SWARMHUD_ENGINE_URL,
    /// SWARMHUD_ENGINE_MODEL, SWARMHUD_STRATA=1, STRATA_METAL_ARENA_GB, STRATA_METAL_KEEP_FREE_GB,
    /// SWARMHUD_SYSTEM_PROMPT, SWARMHUD_MODEL_9B=1.
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let kind = EngineKind::parse(&get("SWARMHUD_ENGINE")?)?;
        let mut c = EngineConfig::new(kind);
        if let Some(u) = get("SWARMHUD_ENGINE_URL") { c.url = u; }
        if let Some(m) = get("SWARMHUD_ENGINE_MODEL") { c.model = m; }
        c.strata_enabled = get("SWARMHUD_STRATA").as_deref() == Some("1");
        if let Some(sp) = get("SWARMHUD_SYSTEM_PROMPT") { c.system_prompt = sp; }
        c.model_9b = get("SWARMHUD_MODEL_9B").as_deref() == Some("1");
        c.strata_metal_arena_gb = get("STRATA_METAL_ARENA_GB").and_then(|v| v.parse().ok());
        c.strata_metal_keep_free_gb = get("STRATA_METAL_KEEP_FREE_GB").and_then(|v| v.parse().ok());
        Some(c)
    }
    /// Environment for launching Strata.
    pub fn strata_env(&self) -> Vec<(&'static str, String)> {
        let mut v = Vec::new();
        if let Some(a) = self.strata_metal_arena_gb { v.push(("STRATA_METAL_ARENA_GB", a.to_string())); }
        if let Some(k) = self.strata_metal_keep_free_gb { v.push(("STRATA_METAL_KEEP_FREE_GB", k.to_string())); }
        v
    }
}

/// Why an engine may not be used on this Mac.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateError {
    /// Strata is off in the node config (the default).
    StrataOff,
    /// Not enough unified memory (GB present, GB needed).
    Ram(u64, u64),
    /// Not enough free internal SSD space (GB free, GB needed), or unknown.
    Disk(Option<u64>, u64),
}

/// Strata gating: enabled in config, >= 24 GB RAM, >= 40 GB free on the internal SSD.
pub fn strata_gate(cfg: &EngineConfig, ram_bytes: u64, free_ssd_bytes: Option<u64>) -> Result<(), GateError> {
    const GB: u64 = 1 << 30;
    if !cfg.strata_enabled { return Err(GateError::StrataOff); }
    if ram_bytes < STRATA_MIN_RAM_GB * GB { return Err(GateError::Ram(ram_bytes / GB, STRATA_MIN_RAM_GB)); }
    match free_ssd_bytes {
        Some(f) if f >= STRATA_MIN_FREE_SSD_GB * 1_000_000_000 => Ok(()),
        f => Err(GateError::Disk(f.map(|b| b / 1_000_000_000), STRATA_MIN_FREE_SSD_GB)),
    }
}

/// Measured figures of one generation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GenMeasure {
    /// Prompt tokens (server usage/timings).
    pub prompt_tokens: u32,
    /// Generated tokens.
    pub gen_tokens: u32,
    /// Decode tok/s.
    pub decode_tps: f32,
    /// Prompt tok/s (server timings when given, else prompt_tokens / time to first token).
    pub prompt_tps: Option<f32>,
    /// Seconds to the first token.
    pub ttft_s: f32,
    /// "server" when the server reported timings, "stream" when measured from chunk arrival.
    pub source: &'static str,
}

#[derive(Debug, Default)]
struct Shared { stats: RuntimeStats, last: Option<GenMeasure> }

/// An engine server reached over a local endpoint. Cheap to clone; clones share the statistics, so
/// a worker thread can generate while the UI reads [ModelRuntime::stats].
#[derive(Clone, Debug)]
pub struct HttpEngine {
    cfg: EngineConfig,
    ep: Endpoint,
    shared: Arc<Mutex<Shared>>,
}

/// Decode-speed history length kept for the plot.
pub const TPS_HISTORY: usize = 64;

impl HttpEngine {
    /// Build an adapter; refuses non-local endpoints.
    pub fn new(cfg: EngineConfig, ctx_max: u32) -> Result<Self, RuntimeError> {
        let ep = Endpoint::parse(&cfg.url)?;
        let stats = RuntimeStats { ctx_max, ..Default::default() };
        Ok(HttpEngine { cfg, ep, shared: Arc::new(Mutex::new(Shared { stats, last: None })) })
    }
    /// The endpoint.
    pub fn endpoint(&self) -> &Endpoint { &self.ep }
    /// The engine kind.
    pub fn kind(&self) -> EngineKind { self.cfg.kind }
    /// Last generation's measurements.
    pub fn last(&self) -> Option<GenMeasure> { self.lock().last.clone() }
    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> { self.shared.lock().unwrap_or_else(|e| e.into_inner()) }
    /// Is the server answering? (GET /v1/models)
    pub fn probe(&self) -> Result<String, RuntimeError> {
        let r = request(&self.ep, "/v1/models", None)?;
        let st = r.status;
        let body = r.text().map_err(|e| RuntimeError::Backend(e.to_string()))?;
        if st != 200 { return Err(RuntimeError::Backend(format!("HTTP {st}"))); }
        let id = Json::parse(&body).and_then(|j| j.get("data").and_then(|d| d.at(0)).and_then(|m| m.get("id")).and_then(Json::str).map(str::to_string));
        Ok(id.unwrap_or_default())
    }

    /// Read what the server really loaded (S3-KV-LABEL): the model's own files and the server's command line.
    /// MLX: "--model" from the server's command line (else the configured model or the spec), resolved to a
    /// local directory or the Hugging Face cache, then config.json and the *.safetensors sizes. llama.cpp and
    /// Strata: "model_path" and "n_ctx" from GET /props, then the GGUF metadata; the KV cache type from the
    /// server's -ctk/-ctv flags (llama-server default f16), "--" when the command line cannot be read.
    pub fn discover(&self, spec: Option<&ModelSpec>) -> Result<ModelInfo, String> {
        let pid = match &self.ep { Endpoint::Tcp(a) => process::listening_pid(a.port()), Endpoint::Unix(_) => None };
        let args = pid.and_then(process::args);
        let cwd = pid.and_then(process::cwd);
        let resolve = |p: &str| -> PathBuf {
            let pb = PathBuf::from(p);
            if pb.is_absolute() { return pb; }
            cwd.as_ref().map(|c| c.join(&pb)).filter(|c| c.exists()).unwrap_or(pb)
        };
        match self.cfg.kind {
            EngineKind::Mlx => {
                let configured = Some(self.cfg.model.clone()).filter(|m| !m.is_empty() && m != "default_model");
                let repo = args.as_deref().and_then(arg_model).or(configured).or_else(|| spec.map(|s| s.id.to_string())).ok_or("no model id")?;
                let local = resolve(&repo);
                let dir = if local.join("config.json").is_file() { local } else {
                    hf_snapshot_dir(&hub_roots(|k| std::env::var(k).ok()), &repo).ok_or_else(|| format!("{repo}: not in the local Hugging Face cache"))?
                };
                let name = repo.trim_end_matches('/').rsplit('/').next().unwrap_or(&repo).to_string();
                let mut info = mlx_dir_info(&dir, &name)?;
                if let Some(a) = &args {
                    let val = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned();
                    if let Some(bits) = val("--kv-bits") { info.kv_type = format!("Q{bits}"); }
                    if let Some(n) = val("--max-kv-size").and_then(|v| v.parse().ok()) { info.ctx_window = Some(n); }
                }
                Ok(info)
            }
            EngineKind::LlamaCpp | EngineKind::Strata => {
                let r = request(&self.ep, "/props", None).map_err(|e| e.to_string())?;
                if r.status != 200 { return Err(format!("/props: HTTP {}", r.status)); }
                let body = r.text().map_err(|e| e.to_string())?;
                let j = Json::parse(&body).ok_or("/props: not JSON")?;
                let path = j.get("model_path").and_then(Json::str).ok_or("/props: no model_path")?;
                let mut info = gguf_info(&resolve(path))?;
                info.ctx_window = j.path(&["default_generation_settings", "n_ctx"]).or_else(|| j.get("n_ctx")).and_then(Json::num).map(|n| n as u32);
                info.kv_type = args.as_deref().map(llama_kv_type).unwrap_or_else(|| "--".into());
                Ok(info)
            }
        }
    }

    /// Stream one chat completion; returns the measurements. Text pieces go to the sink.
    pub fn chat(&self, prompt: &str, max_tokens: u32, sink: &mut dyn FnMut(&str)) -> Result<GenMeasure, RuntimeError> {
        let sys = if self.cfg.system_prompt.is_empty() { String::new() } else { format!("{{\"role\":\"system\",\"content\":{}}},", quote(&self.cfg.system_prompt)) };
        let body = format!(
            "{{\"model\":{},\"messages\":[{sys}{{\"role\":\"user\",\"content\":{}}}],\"max_tokens\":{max_tokens},\"temperature\":0,\"stream\":true,\"stream_options\":{{\"include_usage\":true}},\"chat_template_kwargs\":{{\"enable_thinking\":false}}}}",
            quote(&self.cfg.model), quote(prompt));
        let (peak0, gen0, turns0) = { let mut g = self.lock(); g.stats.inferring = true; g.stats.tps = 0.0; (g.stats.peak_tps, g.stats.gen_tokens, g.stats.turns) };
        let t0 = Instant::now();
        let mut last_hist = t0;
        let res = (|| {
            let mut r = request(&self.ep, "/v1/chat/completions", Some(&body))?;
            if r.status != 200 {
                let st = r.status;
                let t = r.text().unwrap_or_default();
                return Err(RuntimeError::Backend(format!("HTTP {st}: {}", t.chars().take(200).collect::<String>())));
            }
            let (mut first, mut last, mut pieces) = (None::<Instant>, t0, 0u32);
            let (mut usage_p, mut usage_c, mut timings) = (None, None, None::<(f64, f64)>);
            while let Some(line) = r.line().map_err(|e| RuntimeError::Backend(e.to_string()))? {
                let Some(data) = line.strip_prefix("data:") else { continue };
                let data = data.trim();
                if data == "[DONE]" { break; }
                let Some(j) = Json::parse(data) else { continue };
                let txt = j.get("choices").and_then(|c| c.at(0)).and_then(|c| c.path(&["delta", "content"])).and_then(Json::str);
                if let Some(t) = txt.filter(|t| !t.is_empty()) {
                    let now = Instant::now();
                    first.get_or_insert(now);
                    last = now;
                    pieces += 1;
                    {
                        // GEN and TURNS move while the reply streams: the turn counts from its first token,
                        // GEN by streamed pieces (the server's own token count replaces it at the end).
                        let mut g = self.lock();
                        g.stats.turns = turns0 + 1;
                        g.stats.gen_tokens = gen0 + pieces as u64;
                    }
                    // Live decode rate while streaming (measured from arrival times), sampled into the plot
                    // about once a second; the final figure replaces it when the stream ends.
                    let span = now.duration_since(first.unwrap_or(now)).as_secs_f32();
                    if pieces > 1 && span > 0.0 {
                        let live = (pieces - 1) as f32 / span;
                        let mut g = self.lock();
                        g.stats.tps = live;
                        g.stats.peak_tps = peak0.max(live);
                        if now.duration_since(last_hist).as_secs_f32() >= 1.0 {
                            last_hist = now;
                            g.stats.tps_history.push(live);
                            if g.stats.tps_history.len() > TPS_HISTORY { g.stats.tps_history.remove(0); }
                        }
                    }
                    sink(t);
                }
                if let Some(u) = j.get("usage") {
                    usage_p = u.get("prompt_tokens").and_then(Json::num).or(usage_p);
                    usage_c = u.get("completion_tokens").and_then(Json::num).or(usage_c);
                }
                if let Some(t) = j.get("timings") {
                    if let (Some(pp), Some(tg)) = (t.get("prompt_per_second").and_then(Json::num), t.get("predicted_per_second").and_then(Json::num)) { timings = Some((pp, tg)); }
                    usage_p = t.get("prompt_n").and_then(Json::num).or(usage_p);
                    usage_c = t.get("predicted_n").and_then(Json::num).or(usage_c);
                }
            }
            let first = first.ok_or_else(|| RuntimeError::Backend("no tokens in the stream".into()))?;
            let n = usage_c.map(|c| c as u32).unwrap_or(pieces).max(1);
            let ttft = first.duration_since(t0).as_secs_f32();
            let span = last.duration_since(first).as_secs_f32();
            let stream_tps = if n > 1 && span > 0.0 { (n - 1) as f32 / span } else { 0.0 };
            let p = usage_p.map(|p| p as u32).unwrap_or(0);
            Ok(match timings {
                Some((pp, tg)) => GenMeasure { prompt_tokens: p, gen_tokens: n, decode_tps: tg as f32, prompt_tps: Some(pp as f32), ttft_s: ttft, source: "server" },
                None => GenMeasure { prompt_tokens: p, gen_tokens: n, decode_tps: stream_tps, prompt_tps: (p > 0 && ttft > 0.0).then(|| p as f32 / ttft), ttft_s: ttft, source: "stream" },
            })
        })();
        let mut g = self.lock();
        g.stats.inferring = false;
        // Idle: no current decode rate (the measured figure stays in PEAK, the plot and last()).
        g.stats.tps = 0.0;
        if res.is_err() { g.stats.turns = turns0; g.stats.gen_tokens = gen0; }
        if let Ok(m) = &res {
            let s = &mut g.stats;
            s.peak_tps = peak0.max(m.decode_tps);
            s.tps_history.push(m.decode_tps);
            if s.tps_history.len() > TPS_HISTORY { s.tps_history.remove(0); }
            s.gen_tokens = gen0 + m.gen_tokens as u64;
            s.turns = turns0 + 1;
            s.ctx_pos = (m.prompt_tokens + m.gen_tokens).min(s.ctx_max.max(1));
            if let Some(kv) = s.model.as_ref().and_then(|i| i.kv_bytes(s.ctx_pos)) { s.kv_bytes = kv; }
            g.last = Some(m.clone());
        }
        res
    }
}

impl ModelRuntime for HttpEngine {
    fn load(&mut self, spec: &ModelSpec) -> Result<(), RuntimeError> {
        let served = self.probe()?;
        if self.cfg.model.is_empty() {
            // mlx_lm.server: "default_model" is the model it was started with (its /v1/models lists the
            // whole HF cache). llama-server and Strata serve one model and advertise it first.
            self.cfg.model = match self.cfg.kind {
                EngineKind::Mlx => "default_model".to_string(),
                _ if !served.is_empty() => served,
                _ => spec.id.to_string(),
            };
        }
        let info = self.discover(Some(spec)).ok();
        let mut g = self.lock();
        g.stats.ctx_max = info.as_ref().and_then(ModelInfo::window).unwrap_or(spec.ctx_max);
        g.stats.weights_bytes = info.as_ref().and_then(|i| i.weights_bytes).unwrap_or(0);
        g.stats.model = info;
        Ok(())
    }
    fn generate(&mut self, prompt: &str, sink: &mut dyn FnMut(&str)) -> Result<(), RuntimeError> {
        self.chat(prompt, 512, sink).map(|_| ())
    }
    fn stats(&self) -> RuntimeStats { RuntimeStats { engine: Some(self.cfg.kind.label()), ..self.lock().stats.clone() } }
    fn simulated(&self) -> bool { false }
    fn available(&self) -> bool { true }
    fn engine_label(&self) -> Option<&'static str> { Some(self.cfg.kind.label()) }
}
