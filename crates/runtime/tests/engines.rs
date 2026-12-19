//! S3 engine adapter tests against mock local servers (no models, no network beyond loopback).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;
use swarmhud_runtime::engines::{strata_gate, EngineConfig, EngineKind, GateError, HttpEngine, STRATA_MIN_FREE_SSD_GB, STRATA_MIN_RAM_GB};
use swarmhud_runtime::http::Endpoint;
use swarmhud_runtime::{ModelRuntime, RuntimeError};

/// One-shot mock server: answers GET /v1/models, and POST with SSE pieces spaced by gap_ms.
fn mock(pieces: usize, gap_ms: u64, chunked: bool, timings: bool, conns: usize) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    thread::spawn(move || {
        for s in l.incoming().take(conns) {
            let mut s = s.unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let mut len = 0usize;
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if h.trim().is_empty() { break; }
                if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") { len = v.trim().parse().unwrap(); }
            }
            let mut body = vec![0u8; len];
            r.read_exact(&mut body).unwrap();
            if first.starts_with("GET /v1/models") {
                let b = r#"{"object":"list","data":[{"id":"mock-model"}]}"#;
                write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}", b.len()).unwrap();
                continue;
            }
            assert!(String::from_utf8_lossy(&body).contains("\"stream\":true"));
            let te = if chunked { "Transfer-Encoding: chunked\r\n" } else { "" };
            write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n{te}\r\n").unwrap();
            let send = |s: &mut std::net::TcpStream, ev: String| {
                let ev = format!("data: {ev}\n\n");
                if chunked { write!(s, "{:x}\r\n{ev}\r\n", ev.len()).unwrap(); } else { s.write_all(ev.as_bytes()).unwrap(); }
                s.flush().unwrap();
            };
            for i in 0..pieces {
                thread::sleep(Duration::from_millis(gap_ms));
                send(&mut s, format!(r#"{{"choices":[{{"delta":{{"content":"t{i} "}}}}]}}"#));
            }
            let t = if timings { r#","timings":{"prompt_n":40,"prompt_per_second":321.5,"predicted_n":12,"predicted_per_second":45.25}"# } else { "" };
            send(&mut s, format!(r#"{{"choices":[],"usage":{{"prompt_tokens":40,"completion_tokens":{pieces}}}{t}}}"#));
            send(&mut s, "[DONE]".into());
            if chunked { s.write_all(b"0\r\n\r\n").unwrap(); }
        }
    });
    url
}

fn engine(kind: EngineKind, url: String) -> HttpEngine {
    let mut c = EngineConfig::new(kind);
    c.url = url;
    HttpEngine::new(c, 32_768).unwrap()
}

#[test]
fn mlx_style_stream_reports_measured_tok_s() {
    let e = engine(EngineKind::Mlx, mock(11, 20, false, false, 2));
    assert_eq!(e.probe().unwrap(), "mock-model");
    let mut text = String::new();
    let m = e.chat("hi", 64, &mut |t| text.push_str(t)).unwrap();
    assert_eq!(m.source, "stream");
    assert_eq!((m.prompt_tokens, m.gen_tokens), (40, 11));
    // 10 intervals of at least 20 ms (sleep can only overshoot, e.g. on a busy niced host): the measured
    // rate is positive and can never exceed ~50 tok/s.
    assert!(m.decode_tps > 0.0 && m.decode_tps < 55.0, "tps {}", m.decode_tps);
    assert!(text.starts_with("t0 t1 "));
    let s = e.stats();
    // Back to idle after the stream: no current rate, the measured one kept as peak and last plot point.
    assert_eq!((s.tps, s.peak_tps, s.gen_tokens, s.turns, s.ctx_pos), (0.0, m.decode_tps, 11, 1, 51));
    assert_eq!(s.tps_history.last(), Some(&m.decode_tps));
    assert!(!s.inferring && e.available() && !e.simulated());
    assert_eq!(e.engine_label(), Some("MLX"));
}

#[test]
fn llama_server_timings_are_used_when_present() {
    let e = engine(EngineKind::LlamaCpp, mock(12, 1, true, true, 1));
    let m = e.chat("hi", 64, &mut |_| {}).unwrap();
    assert_eq!(m.source, "server");
    assert_eq!((m.decode_tps, m.prompt_tps, m.gen_tokens), (45.25, Some(321.5), 12));
    assert_eq!(e.stats().tps_history.last(), Some(&45.25));
    assert_eq!((e.stats().tps, e.stats().peak_tps), (0.0, 45.25));
    assert_eq!(e.engine_label(), Some("LLAMA.CPP"));
}

#[test]
fn strata_adapter_works_against_a_mock_but_is_gated_off_by_default() {
    let mut c = EngineConfig::new(EngineKind::Strata);
    assert!(!c.strata_enabled, "Strata must be OFF by default");
    assert_eq!(strata_gate(&c, 64 << 30, Some(500_000_000_000)), Err(GateError::StrataOff));
    c.strata_enabled = true;
    // BotMachine: 16 GB -> refused.
    assert_eq!(strata_gate(&c, 16 << 30, Some(500_000_000_000)), Err(GateError::Ram(16, STRATA_MIN_RAM_GB)));
    // 24 GB with too little disk, unknown disk, then enough.
    assert_eq!(strata_gate(&c, 24 << 30, Some(39_000_000_000)), Err(GateError::Disk(Some(39), STRATA_MIN_FREE_SSD_GB)));
    assert_eq!(strata_gate(&c, 24 << 30, None), Err(GateError::Disk(None, STRATA_MIN_FREE_SSD_GB)));
    assert_eq!(strata_gate(&c, 24 << 30, Some(40_000_000_000)), Ok(()));
    c.strata_metal_arena_gb = Some(10.5);
    c.strata_metal_keep_free_gb = Some(7.0);
    assert_eq!(c.strata_env(), vec![("STRATA_METAL_ARENA_GB", "10.5".to_string()), ("STRATA_METAL_KEEP_FREE_GB", "7".to_string())]);
    assert!(EngineKind::Strata.speed_class().contains("not yet measured at 24 GB"));
    // The adapter itself speaks the same local OpenAI API.
    let e = engine(EngineKind::Strata, mock(4, 5, false, false, 1));
    assert_eq!(e.chat("hi", 8, &mut |_| {}).unwrap().gen_tokens, 4);
    assert_eq!(e.engine_label(), Some("STRATA"));
}

#[test]
fn config_from_vars() {
    let vars = |k: &str| match k {
        "SWARMHUD_ENGINE" => Some("llamacpp".to_string()),
        "STRATA_METAL_ARENA_GB" => Some("12".into()),
        "STRATA_METAL_KEEP_FREE_GB" => Some("8".into()),
        _ => None,
    };
    let c = EngineConfig::from_vars(vars).unwrap();
    assert_eq!((c.kind, c.url.as_str(), c.strata_enabled), (EngineKind::LlamaCpp, "http://127.0.0.1:18431", false));
    assert_eq!((c.strata_metal_arena_gb, c.strata_metal_keep_free_gb), (Some(12.0), Some(8.0)));
    assert!(EngineConfig::from_vars(|_| None).is_none());
}

/// Host part of a URL found in source text (up to the port, path, quote or bracket end).
fn host_of(u: &str) -> String {
    if u.starts_with('[') { return u.chars().take_while(|c| *c != ']').collect::<String>() + "]"; }
    u.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '{' | '}')).collect()
}

#[test]
fn no_cloud_calls_every_engine_endpoint_is_local() {
    for k in [EngineKind::Mlx, EngineKind::LlamaCpp, EngineKind::Strata] {
        let e = Endpoint::parse(k.default_url()).unwrap();
        assert!(e.is_local(), "{k:?} default endpoint {}", k.default_url());
    }
    for bad in ["https://api.openai.com/v1", "http://api.anthropic.com:80", "http://10.77.0.12:18430", "http://8.8.8.8:80"] {
        let mut c = EngineConfig::new(EngineKind::Mlx);
        c.url = bad.into();
        assert!(matches!(HttpEngine::new(c, 1), Err(RuntimeError::NotLocal(_))), "{bad} accepted");
    }
    // Source scan: no http(s) URL in any crate's source may point anywhere but loopback.
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut bad = Vec::new();
    for c in std::fs::read_dir(&root).unwrap() {
        let src = c.unwrap().path().join("src");
        let Ok(rd) = std::fs::read_dir(&src) else { continue };
        for f in rd {
            let p = f.unwrap().path();
            if p.extension().and_then(|e| e.to_str()) != Some("rs") { continue; }
            let t = std::fs::read_to_string(&p).unwrap();
            // Unit-test modules (after #[cfg(test)]) hold deliberately bad URLs to prove they are refused.
            for (i, line) in t.lines().enumerate().take_while(|(_, l)| !l.contains("#[cfg(test)]")) {
                for (k, _) in line.match_indices("http") {
                    let tail = &line[k..];
                    let Some(u) = tail.strip_prefix("https://").or_else(|| tail.strip_prefix("http://")) else { continue };
                    let host = host_of(u);
                    let ok = matches!(host.as_str(), "127.0.0.1" | "localhost" | "[::1]") || host.starts_with('{') || host.is_empty();
                    if !ok { bad.push(format!("{}:{}: {host}", p.display(), i + 1)); }
                }
            }
        }
    }
    assert!(bad.is_empty(), "non-local URLs in source: {bad:#?}");
}

/// Mock that records the POST body it received.
fn mock_capture(pieces: usize, gap_ms: u64) -> (String, std::sync::Arc<std::sync::Mutex<String>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let got = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let g2 = got.clone();
    thread::spawn(move || {
        let mut s = l.incoming().next().unwrap().unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut len = 0usize;
        loop {
            let mut h = String::new();
            r.read_line(&mut h).unwrap();
            if h.trim().is_empty() { break; }
            if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") { len = v.trim().parse().unwrap(); }
        }
        let mut body = vec![0u8; len];
        r.read_exact(&mut body).unwrap();
        *g2.lock().unwrap() = String::from_utf8_lossy(&body).into_owned();
        write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n").unwrap();
        for i in 0..pieces {
            thread::sleep(Duration::from_millis(gap_ms));
            write!(s, "data: {{\"choices\":[{{\"delta\":{{\"content\":\"t{i} \"}}}}]}}\n\n").unwrap();
            s.flush().unwrap();
        }
        write!(s, "data: [DONE]\n\n").unwrap();
    });
    (url, got)
}

#[test]
fn default_system_prompt_is_factual_and_sent_from_node_config() {
    use swarmhud_runtime::engines::DEFAULT_SYSTEM_PROMPT;
    for fact in ["swarm terminal HUD", "Apple Silicon", "MLX", "llama.cpp", "Thunderbolt Bridge", "Ethernet", "Wi-Fi", "HMAC",
        "Doctor", "Witness", "Owner", "WASM A/B repair slot", "no cloud"] {
        assert!(DEFAULT_SYSTEM_PROMPT.contains(fact), "system prompt lacks {fact:?}");
    }
    assert!(DEFAULT_SYSTEM_PROMPT.len() < 1000, "keep it short for a small model");
    // Default config sends it as the first message.
    let (url, got) = mock_capture(2, 1);
    let e = engine(EngineKind::Mlx, url);
    e.chat("What is a SwarmHUD node?", 8, &mut |_| {}).unwrap();
    let body = got.lock().unwrap().clone();
    let j = swarmhud_runtime::json::Json::parse(&body).unwrap();
    let msgs = j.get("messages").unwrap();
    assert_eq!(msgs.at(0).and_then(|m| m.get("role")).and_then(swarmhud_runtime::json::Json::str), Some("system"));
    assert_eq!(msgs.at(0).and_then(|m| m.get("content")).and_then(swarmhud_runtime::json::Json::str), Some(DEFAULT_SYSTEM_PROMPT));
    assert_eq!(msgs.at(1).and_then(|m| m.get("role")).and_then(swarmhud_runtime::json::Json::str), Some("user"));
    // Node config replaces it; an empty value sends none.
    let c = EngineConfig::from_vars(|k| match k { "SWARMHUD_ENGINE" => Some("mlx".into()), "SWARMHUD_SYSTEM_PROMPT" => Some("Be terse.".into()), _ => None }).unwrap();
    assert_eq!(c.system_prompt, "Be terse.");
    let (url, got) = mock_capture(2, 1);
    let mut c0 = EngineConfig::new(EngineKind::LlamaCpp);
    c0.url = url;
    c0.system_prompt.clear();
    HttpEngine::new(c0, 1).unwrap().chat("hi", 8, &mut |_| {}).unwrap();
    assert!(!got.lock().unwrap().contains("\"system\""));
}

#[test]
fn nine_b_is_opt_in_on_16_gb_nodes_and_off_by_default() {
    use swarmhud_runtime::engines::OPT_IN_9B_MLX_REPO;
    let gb16 = Some(16u64 << 30);
    let mut c = EngineConfig::new(EngineKind::Mlx);
    assert!(!c.model_9b);
    assert_eq!(c.mlx_model(gb16), "default_model");
    let on = EngineConfig::from_vars(|k| match k { "SWARMHUD_ENGINE" => Some("mlx".into()), "SWARMHUD_MODEL_9B" => Some("1".into()), _ => None }).unwrap();
    assert!(on.model_9b);
    assert_eq!(on.mlx_model(gb16), OPT_IN_9B_MLX_REPO);
    assert_eq!(on.mlx_model(Some(8 << 30)), "default_model", "never on an 8 GB node");
    assert_eq!(on.mlx_model(None), "default_model", "unknown RAM: stay on the default");
    c.model = "mlx-community/Qwen3.5-4B-MLX-4bit".into();
    c.model_9b = true;
    assert_eq!(c.mlx_model(gb16), "mlx-community/Qwen3.5-4B-MLX-4bit", "an explicit model wins");
}

#[test]
fn tok_s_updates_while_streaming_and_returns_to_idle() {
    let (url, _got) = mock_capture(30, 50);
    let e = engine(EngineKind::Mlx, url);
    let watcher = e.clone();
    let mut seen = Vec::new();
    e.chat("hi", 64, &mut |_| { let s = watcher.stats(); seen.push((s.inferring, s.tps)); assert!(s.peak_tps >= s.tps); }).unwrap();
    assert!(seen.iter().all(|(inf, _)| *inf), "inferring during the stream");
    let live: Vec<f32> = seen.iter().map(|(_, t)| *t).filter(|t| *t > 0.0).collect();
    assert!(live.len() >= 20, "live tok/s should be set during the stream: {seen:?}");
    assert!(live.iter().all(|t| *t < 25.0), "50 ms gaps cap the rate at ~20 tok/s: {live:?}");
    let s = e.stats();
    assert!(!s.inferring && s.tps == 0.0 && s.peak_tps > 0.0);
    assert_eq!(s.peak_tps, e.last().unwrap().decode_tps, "peak settles on the measured figure (first turn)");
    assert!(s.tps_history.len() >= 2, "live samples plus the final figure: {:?}", s.tps_history);
}

/// S3 polish: GEN and TURNS move while the reply streams (not only when it ends); the server's own count
/// replaces the streamed piece count at the end.
#[test]
fn gen_and_turns_update_live_while_streaming() {
    use swarmhud_runtime::ModelRuntime;
    let (url, _got) = mock_capture(6, 150);
    let e = engine(EngineKind::Mlx, url);
    let e2 = e.clone();
    let h = thread::spawn(move || e2.chat("hi", 16, &mut |_| {}).unwrap());
    let mut seen_mid = false;
    let t0 = std::time::Instant::now();
    while !h.is_finished() && t0.elapsed() < Duration::from_secs(10) {
        let s = e.stats();
        if s.inferring && s.turns == 1 && (1..6).contains(&s.gen_tokens) { seen_mid = true; }
        thread::sleep(Duration::from_millis(20));
    }
    let m = h.join().unwrap();
    assert!(seen_mid, "GEN/TURNS did not move mid-stream");
    let s = e.stats();
    assert_eq!((s.turns, s.gen_tokens, s.inferring), (1, m.gen_tokens as u64, false));
}
