//! What the loaded model really is, read from its own files (S3-KV-LABEL / S3 polish): layer count,
//! how many layers keep a KV cache (hybrid linear/full attention models), the KV cache type actually in
//! use, weights size on disk and context lengths. Nothing here is hard-coded per model.
//!
//! Sources:
//! - MLX: the model directory's config.json (text_config.* first, then top level): num_hidden_layers,
//!   layer_types / full_attention_interval, dtype / torch_dtype (the KV cache dtype of mlx-lm without KV
//!   quantization), max_position_embeddings, num_key_value_heads, head_dim; weights = sum of *.safetensors.
//! - llama.cpp: GGUF metadata (`<arch>.block_count`, `<arch>.full_attention_interval`, `<arch>.context_length`,
//!   `<arch>.attention.head_count_kv` / key_length); weights = the .gguf file size; KV type from the server's
//!   own command line (-ctk/--cache-type-k, -ctv/--cache-type-v; llama-server's default is f16).

use crate::json::Json;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

/// Model facts read from the model's files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelInfo {
    /// Display name (MLX directory repo name, or the GGUF file stem).
    pub name: String,
    /// Transformer layers.
    pub layers: u32,
    /// Layers that keep a KV cache, when fewer than all (hybrid linear/full attention).
    pub kv_layers: Option<u32>,
    /// KV cache type in use, upper case ("BF16", "FP16", "Q4_0"), or "--" when it could not be read.
    pub kv_type: String,
    /// Weights size on disk, bytes.
    pub weights_bytes: Option<u64>,
    /// Trained (native) context length, tokens.
    pub native_ctx: Option<u32>,
    /// Context window the server was started with, tokens (llama.cpp n_ctx), when it caps the model.
    pub ctx_window: Option<u32>,
    /// KV heads (for the KV size estimate).
    pub kv_heads: Option<u32>,
    /// Head dimension (for the KV size estimate).
    pub head_dim: Option<u32>,
    /// Where the facts were read from (file path).
    pub source: String,
}

impl ModelInfo {
    /// RING-0 RUNTIME KV row: "32L (8 KV) BF16 (MLX)", or "36L FP16 (MLX)" when every layer keeps KV.
    pub fn kv_row(&self, engine: &str) -> String {
        match self.kv_layers.filter(|k| *k < self.layers) {
            Some(k) => format!("{}L ({k} KV) {} ({engine})", self.layers, self.kv_type),
            None => format!("{}L {} ({engine})", self.layers, self.kv_type),
        }
    }
    /// Context window in use: the server's cap, else the native length.
    pub fn window(&self) -> Option<u32> { self.ctx_window.or(self.native_ctx) }
    /// KV cache bytes for this many cached tokens (K and V, KV layers only), when the type is known.
    pub fn kv_bytes(&self, tokens: u32) -> Option<u64> {
        let per_elem_x32 = kv_bytes_per_32(&self.kv_type)?;
        let layers = self.kv_layers.unwrap_or(self.layers) as u64;
        let elems = 2 * layers * self.kv_heads? as u64 * self.head_dim? as u64 * tokens as u64;
        Some(elems * per_elem_x32 / 32)
    }
}

/// Row text when the runtime is the labelled simulation.
pub const KV_ROW_SIM: &str = "-- (SIM)";

/// Bytes per 32 elements of a KV cache type (ggml block sizes), None if unknown.
pub fn kv_bytes_per_32(t: &str) -> Option<u64> {
    match t { "FP32" => Some(128), "FP16" | "BF16" => Some(64), "Q8_0" => Some(34), "Q5_0" => Some(22), "Q5_1" => Some(24), "Q4_0" => Some(18), "Q4_1" => Some(20), "IQ4_NL" => Some(18), _ => None }
}

/// Normalise a dtype / cache-type spelling to the label shown: bfloat16 -> BF16, float16|f16 -> FP16, q4_0 -> Q4_0.
pub fn dtype_label(s: &str) -> String {
    match s.trim().to_ascii_lowercase().as_str() {
        "bfloat16" | "bf16" => "BF16".into(),
        "float16" | "f16" | "fp16" | "half" => "FP16".into(),
        "float32" | "f32" | "fp32" => "FP32".into(),
        "" => "--".into(),
        other => other.to_ascii_uppercase(),
    }
}

fn cfg_u32(c: &Json, t: &Json, k: &str) -> Option<u32> { t.get(k).or_else(|| c.get(k)).and_then(Json::num).map(|v| v as u32) }

/// Parse an MLX / Hugging Face config.json. Returns the info without name, weights and source.
pub fn parse_hf_config(text: &str) -> Result<ModelInfo, String> {
    let c = Json::parse(text).ok_or("config.json: not JSON")?;
    let t = c.get("text_config").unwrap_or(&c);
    let layers = cfg_u32(&c, t, "num_hidden_layers").ok_or("config.json: no num_hidden_layers")?;
    let kv_layers = match t.get("layer_types").or_else(|| c.get("layer_types")) {
        Some(Json::Arr(a)) => Some(a.iter().filter(|v| v.str() == Some("full_attention")).count() as u32),
        _ => cfg_u32(&c, t, "full_attention_interval").filter(|i| *i > 0).map(|i| layers / i),
    };
    let dtype = ["dtype", "torch_dtype"].iter().find_map(|k| t.get(k).or_else(|| c.get(k)).and_then(Json::str)).unwrap_or("");
    let heads = cfg_u32(&c, t, "num_attention_heads");
    let head_dim = cfg_u32(&c, t, "head_dim").or_else(|| Some(cfg_u32(&c, t, "hidden_size")? / heads?));
    Ok(ModelInfo {
        layers, kv_layers, kv_type: dtype_label(dtype), native_ctx: cfg_u32(&c, t, "max_position_embeddings"),
        kv_heads: cfg_u32(&c, t, "num_key_value_heads").or(heads), head_dim, ..Default::default()
    })
}

/// Info for an MLX model directory (config.json plus the *.safetensors sizes).
pub fn mlx_dir_info(dir: &Path, name: &str) -> Result<ModelInfo, String> {
    let cfg = dir.join("config.json");
    let text = std::fs::read_to_string(&cfg).map_err(|e| format!("{}: {e}", cfg.display()))?;
    let mut info = parse_hf_config(&text)?;
    let mut total = 0u64;
    for e in std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) == Some("safetensors") {
            total += std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0); // follows HF cache symlinks
        }
    }
    info.weights_bytes = (total > 0).then_some(total);
    info.name = name.to_string();
    info.source = cfg.display().to_string();
    Ok(info)
}

/// Hugging Face hub cache roots, in lookup order: $HF_HUB_CACHE, $HF_HOME/hub, ~/.cache/huggingface/hub.
pub fn hub_roots(get: impl Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(c) = get("HF_HUB_CACHE") { v.push(PathBuf::from(c)); }
    if let Some(h) = get("HF_HOME") { v.push(PathBuf::from(h).join("hub")); }
    if let Some(h) = get("HOME") { v.push(PathBuf::from(h).join(".cache/huggingface/hub")); }
    v
}

/// Snapshot directory of a hub repo ("org/name") that holds a config.json, under one of the roots.
pub fn hf_snapshot_dir(roots: &[PathBuf], repo: &str) -> Option<PathBuf> {
    let d = format!("models--{}", repo.replace('/', "--"));
    roots.iter().find_map(|r| {
        let snaps = r.join(&d).join("snapshots");
        let mut v: Vec<PathBuf> = std::fs::read_dir(snaps).ok()?.flatten().map(|e| e.path()).filter(|p| p.join("config.json").is_file()).collect();
        v.sort();
        v.pop()
    })
}

/// KV cache type from a llama-server command line (-ctk/--cache-type-k, -ctv/--cache-type-v). Both
/// default to f16 in llama-server. "Q4_0", or "Q8_0/FP16" when K and V differ.
pub fn llama_kv_type(args: &[String]) -> String {
    let find = |short: &str, long: &str| {
        args.iter().enumerate().find_map(|(i, a)| {
            if a == short || a == long { args.get(i + 1).cloned() } else { a.strip_prefix(&format!("{long}=")).map(str::to_string) }
        }).unwrap_or_else(|| "f16".into())
    };
    let (k, v) = (dtype_label(&find("-ctk", "--cache-type-k")), dtype_label(&find("-ctv", "--cache-type-v")));
    if k == v { k } else { format!("{k}/{v}") }
}

/// Value of "--model X" (or "--model=X") on an mlx-lm server command line ("-m" there is Python's module flag).
pub fn arg_model(args: &[String]) -> Option<String> {
    args.iter().enumerate().find_map(|(i, a)| match a.as_str() {
        "--model" => args.get(i + 1).cloned(),
        _ => a.strip_prefix("--model=").map(str::to_string),
    })
}

// ---- GGUF metadata (v2/v3), read sequentially; tensors are never touched ----

#[derive(Debug, Clone, PartialEq)]
enum GVal { U(u64), I(i64), F(f64), S(String), Arr(Vec<GVal>), Skipped }

fn rd<const N: usize>(r: &mut impl Read) -> std::io::Result<[u8; N]> { let mut b = [0u8; N]; r.read_exact(&mut b)?; Ok(b) }
fn rd_u64(r: &mut impl Read) -> std::io::Result<u64> { Ok(u64::from_le_bytes(rd::<8>(r)?)) }
fn rd_str(r: &mut impl Read) -> std::io::Result<String> {
    let n = rd_u64(r)?;
    if n > 1 << 20 { return Err(std::io::Error::other("gguf string too long")); }
    let mut b = vec![0u8; n as usize];
    r.read_exact(&mut b)?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}
fn rd_val(r: &mut impl Read, ty: u32, keep: bool) -> std::io::Result<GVal> {
    Ok(match ty {
        0 => GVal::U(rd::<1>(r)?[0] as u64),
        1 => GVal::I(rd::<1>(r)?[0] as i8 as i64),
        2 => GVal::U(u16::from_le_bytes(rd::<2>(r)?) as u64),
        3 => GVal::I(i16::from_le_bytes(rd::<2>(r)?) as i64),
        4 => GVal::U(u32::from_le_bytes(rd::<4>(r)?) as u64),
        5 => GVal::I(i32::from_le_bytes(rd::<4>(r)?) as i64),
        6 => GVal::F(f32::from_le_bytes(rd::<4>(r)?) as f64),
        7 => GVal::U(rd::<1>(r)?[0] as u64),
        8 => GVal::S(rd_str(r)?),
        9 => {
            let et = u32::from_le_bytes(rd::<4>(r)?);
            let n = rd_u64(r)?;
            let keep = keep && n <= 4096;
            let mut v = Vec::new();
            for _ in 0..n { let x = rd_val(r, et, keep)?; if keep { v.push(x); } }
            if keep { GVal::Arr(v) } else { GVal::Skipped }
        }
        10 => GVal::U(rd_u64(r)?),
        11 => GVal::I(i64::from_le_bytes(rd::<8>(r)?)),
        12 => GVal::F(f64::from_le_bytes(rd::<8>(r)?)),
        _ => return Err(std::io::Error::other(format!("gguf: unknown value type {ty}"))),
    })
}

/// GGUF metadata key/values (arrays longer than 4096 entries, e.g. the vocabulary, are skipped).
pub fn gguf_metadata(path: &Path) -> Result<Vec<(String, String)>, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut r = BufReader::with_capacity(1 << 16, f);
    let e = |e: std::io::Error| format!("{}: {e}", path.display());
    if &rd::<4>(&mut r).map_err(e)? != b"GGUF" { return Err(format!("{}: not a GGUF file", path.display())); }
    let ver = u32::from_le_bytes(rd::<4>(&mut r).map_err(e)?);
    if !(2..=3).contains(&ver) { return Err(format!("GGUF version {ver} not supported")); }
    let _tensors = rd_u64(&mut r).map_err(e)?;
    let n = rd_u64(&mut r).map_err(e)?;
    let mut out = Vec::new();
    for _ in 0..n {
        let k = rd_str(&mut r).map_err(e)?;
        let ty = u32::from_le_bytes(rd::<4>(&mut r).map_err(e)?);
        let v = rd_val(&mut r, ty, true).map_err(e)?;
        let s = match v {
            GVal::U(x) => x.to_string(), GVal::I(x) => x.to_string(), GVal::F(x) => x.to_string(), GVal::S(x) => x,
            GVal::Arr(a) => a.iter().map(|x| match x { GVal::U(u) => u.to_string(), GVal::I(i) => i.to_string(), GVal::F(f) => f.to_string(), GVal::S(s) => s.clone(), _ => String::new() }).collect::<Vec<_>>().join(","),
            GVal::Skipped => continue,
        };
        out.push((k, s));
    }
    Ok(out)
}

/// Info for a GGUF model file (metadata plus file size). The KV type is filled in by the caller.
pub fn gguf_info(path: &Path) -> Result<ModelInfo, String> {
    let md = gguf_metadata(path)?;
    let get = |k: &str| md.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str());
    let arch = get("general.architecture").ok_or("GGUF: no general.architecture")?;
    let num = |k: &str| get(&format!("{arch}.{k}")).and_then(|v| v.split(',').find_map(|x| x.parse::<u32>().ok()));
    // block_count includes the MTP / next-token-prediction blocks (<arch>.nextn_predict_layers); those are not
    // decoder layers, so they are not counted (Qwen3.5-4B MTP GGUF: 33 blocks = 32 layers + 1 MTP head).
    let layers = num("block_count").ok_or("GGUF: no block_count")?.saturating_sub(num("nextn_predict_layers").unwrap_or(0));
    // Per-layer head_count_kv arrays have 0 for layers without attention (hybrid models).
    let kv_from_arr = get(&format!("{arch}.attention.head_count_kv")).filter(|v| v.contains(','))
        .map(|v| v.split(',').filter(|x| x.parse::<u32>().map(|n| n > 0).unwrap_or(false)).count() as u32);
    let kv_layers = kv_from_arr.or_else(|| num("full_attention_interval").filter(|i| *i > 0).map(|i| layers / i));
    let kv_heads = get(&format!("{arch}.attention.head_count_kv")).and_then(|v| v.split(',').filter_map(|x| x.parse::<u32>().ok()).find(|n| *n > 0));
    let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("model").to_string();
    Ok(ModelInfo {
        name, layers, kv_layers, kv_type: "--".into(),
        weights_bytes: std::fs::metadata(path).ok().map(|m| m.len()),
        native_ctx: num("context_length"), ctx_window: None, kv_heads,
        head_dim: num("attention.key_length"), source: path.display().to_string(),
    })
}

/// Local process facts for the server listening on a loopback TCP port, read with the macOS/BSD
/// tools lsof and ps (no network access). None when they cannot be read.
pub mod process {
    use std::path::PathBuf;
    use std::process::Command;
    fn out(cmd: &str, args: &[&str]) -> Option<String> {
        let o = Command::new(cmd).args(args).output().ok()?;
        o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
    }
    /// PID of the process listening on this TCP port.
    pub fn listening_pid(port: u16) -> Option<u32> {
        out("lsof", &["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-t"])?.lines().next()?.trim().parse().ok()
    }
    /// Command line, split on whitespace.
    pub fn args(pid: u32) -> Option<Vec<String>> {
        let s = out("ps", &["-o", "args=", "-p", &pid.to_string()])?;
        let v: Vec<String> = s.split_whitespace().map(str::to_string).collect();
        (!v.is_empty()).then_some(v)
    }
    /// Working directory.
    pub fn cwd(pid: u32) -> Option<PathBuf> {
        out("lsof", &["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"])?.lines().find_map(|l| l.strip_prefix('n').map(PathBuf::from))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// config.json of mlx-community/Qwen3.5-4B-MLX-4bit, reduced to the keys read (values as on BotMachine).
    const QWEN35_CFG: &str = r#"{"model_type":"qwen3_5","quantization":{"group_size":64,"bits":4},
      "text_config":{"num_hidden_layers":32,"full_attention_interval":4,"dtype":"bfloat16","num_key_value_heads":4,"head_dim":256,
      "num_attention_heads":16,"max_position_embeddings":262144,
      "layer_types":["linear_attention","linear_attention","linear_attention","full_attention","linear_attention","linear_attention","linear_attention","full_attention",
      "linear_attention","linear_attention","linear_attention","full_attention","linear_attention","linear_attention","linear_attention","full_attention",
      "linear_attention","linear_attention","linear_attention","full_attention","linear_attention","linear_attention","linear_attention","full_attention",
      "linear_attention","linear_attention","linear_attention","full_attention","linear_attention","linear_attention","linear_attention","full_attention"]}}"#;

    #[test]
    fn layer_count_is_read_from_model_config() {
        let i = parse_hf_config(QWEN35_CFG).unwrap();
        assert_eq!((i.layers, i.kv_layers, i.kv_type.as_str(), i.native_ctx), (32, Some(8), "BF16", Some(262144)));
        assert_eq!(i.kv_row("MLX"), "32L (8 KV) BF16 (MLX)");
        // A different config gives different numbers: nothing is hard-coded.
        let dense = parse_hf_config(r#"{"num_hidden_layers":36,"torch_dtype":"float16","num_key_value_heads":8,"head_dim":128}"#).unwrap();
        assert_eq!((dense.layers, dense.kv_layers), (36, None));
        assert_eq!(dense.kv_row("MLX"), "36L FP16 (MLX)");
        // Interval only (no layer_types).
        let hy = parse_hf_config(r#"{"text_config":{"num_hidden_layers":48,"full_attention_interval":4,"dtype":"bfloat16"}}"#).unwrap();
        assert_eq!(hy.kv_row("MLX"), "48L (12 KV) BF16 (MLX)");
        assert!(parse_hf_config(r#"{"dtype":"bfloat16"}"#).is_err());
    }

    #[test]
    fn kv_type_formatting() {
        let a = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(llama_kv_type(&a("llama-server -m x.gguf -ctk q4_0 -ctv q4_0")), "Q4_0");
        assert_eq!(llama_kv_type(&a("llama-server -m x.gguf")), "FP16");
        assert_eq!(llama_kv_type(&a("llama-server --cache-type-k=q8_0")), "Q8_0/FP16");
        assert_eq!(dtype_label("bfloat16"), "BF16");
        assert_eq!(dtype_label("f16"), "FP16");
        assert_eq!(arg_model(&a("python -m mlx_lm server --model mlx-community/Qwen3.5-4B-MLX-4bit --port 18430")).as_deref(), Some("mlx-community/Qwen3.5-4B-MLX-4bit"));
        let mut i = parse_hf_config(QWEN35_CFG).unwrap();
        i.kv_type = "Q4_0".into();
        assert_eq!(i.kv_row("LLAMA.CPP"), "32L (8 KV) Q4_0 (LLAMA.CPP)");
        // 8 KV layers x K+V x 4 heads x 256 dims x 1000 tokens: BF16 2 B, Q4_0 18 B per 32.
        assert_eq!(i.kv_bytes(1000), Some(2 * 8 * 4 * 256 * 1000 * 18 / 32));
        i.kv_type = "--".into();
        assert_eq!(i.kv_bytes(1000), None);
    }

    fn gguf_bytes(kv: &[(&str, u32, Vec<u8>)]) -> Vec<u8> {
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend(0u64.to_le_bytes());
        b.extend((kv.len() as u64).to_le_bytes());
        for (k, t, v) in kv {
            b.extend((k.len() as u64).to_le_bytes());
            b.extend(k.as_bytes());
            b.extend(t.to_le_bytes());
            b.extend(v);
        }
        b
    }
    fn s(v: &str) -> Vec<u8> { let mut b = (v.len() as u64).to_le_bytes().to_vec(); b.extend(v.as_bytes()); b }

    #[test]
    fn gguf_layers_are_read_from_metadata() {
        let mut arr = 4u32.to_le_bytes().to_vec(); // array of u32
        arr.extend(8u64.to_le_bytes());
        for n in [0u32, 0, 0, 4, 0, 0, 0, 4] { arr.extend(n.to_le_bytes()); }
        let bytes = gguf_bytes(&[
            ("general.architecture", 8, s("qwen35")),
            ("qwen35.block_count", 4, 9u32.to_le_bytes().to_vec()),
            ("qwen35.nextn_predict_layers", 4, 1u32.to_le_bytes().to_vec()),
            ("qwen35.context_length", 4, 262144u32.to_le_bytes().to_vec()),
            ("qwen35.attention.head_count_kv", 9, arr),
            ("qwen35.attention.key_length", 4, 256u32.to_le_bytes().to_vec()),
        ]);
        let dir = std::env::temp_dir().join(format!("swarmhud-gguf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("Tiny-IQ4_XS.gguf");
        std::fs::write(&p, &bytes).unwrap();
        let i = gguf_info(&p).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!((i.layers, i.kv_layers, i.kv_heads, i.head_dim, i.native_ctx), (8, Some(2), Some(4), Some(256), Some(262144)));
        assert_eq!(i.name, "Tiny-IQ4_XS");
        assert_eq!(i.weights_bytes, Some(bytes.len() as u64));
    }

    #[test]
    fn mlx_dir_reads_config_and_weights() {
        let dir = std::env::temp_dir().join(format!("swarmhud-mlx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), QWEN35_CFG).unwrap();
        std::fs::write(dir.join("model.safetensors"), vec![0u8; 1234]).unwrap();
        let i = mlx_dir_info(&dir, "Qwen3.5-4B-MLX-4bit").unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!((i.layers, i.weights_bytes), (32, Some(1234)));
        let roots = hub_roots(|k| (k == "HF_HOME").then(|| "/nonexistent".to_string()));
        assert_eq!(roots, vec![PathBuf::from("/nonexistent/hub")]);
        assert!(hf_snapshot_dir(&roots, "a/b").is_none());
    }
}
