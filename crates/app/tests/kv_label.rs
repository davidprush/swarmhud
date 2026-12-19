//! S3-KV-LABEL and S3 polish: the RING-0 RUNTIME KV row, the INFERENCE KV type, the context lengths and the
//! weights size come from the live engine's loaded model (its own files), from the labelled simulation, or
//! are "--" - never a hard-coded model fact.

use swarmhud::{buffer_text, build_view, golden_fixture_path, golden_view, launches_app, render_buffer, Fixture, Inputs, NodeConfig, UiState, REF_COLS, REF_ROWS};
use swarmhud_runtime::model_info::parse_hf_config;
use swarmhud_runtime::{ModelInfo, RuntimeStats};
use swarmhud_tui::{Action, Focus, GlyphSet, Tab, Theme};

fn fixture() -> Fixture { Fixture::parse(&std::fs::read_to_string(golden_fixture_path()).unwrap(), "BotMachine recording") }

const QWEN35: &str = r#"{"text_config":{"num_hidden_layers":32,"full_attention_interval":4,"dtype":"bfloat16","num_key_value_heads":4,"head_dim":256,"max_position_embeddings":262144}}"#;

fn mlx_info() -> ModelInfo {
    let mut i = parse_hf_config(QWEN35).unwrap();
    i.name = "Qwen3.5-4B-MLX-4bit".into();
    i.weights_bytes = Some(3_034_300_695);
    i
}

fn screen(runtime: Option<(RuntimeStats, bool)>) -> String {
    let fx = fixture();
    let inp = Inputs { cfg: NodeConfig::default(), snap: &fx.snap, busy: &fx.busy, uptime_s: Some(13), runtime, swarm: None, io_desc: "TTY".into(), glyphs: GlyphSet::Full };
    buffer_text(&render_buffer(&build_view(&inp, &UiState::default()), &Theme::huddy(), REF_COLS, REF_ROWS))
}

fn live(engine: &'static str, info: Option<ModelInfo>, ctx_pos: u32) -> RuntimeStats {
    let ctx_max = info.as_ref().and_then(ModelInfo::window).unwrap_or(0);
    RuntimeStats { engine: Some(engine), ctx_pos, ctx_max, weights_bytes: info.as_ref().and_then(|i| i.weights_bytes).unwrap_or(0), gen_tokens: 55, turns: 1, model: info, ..Default::default() }
}

#[test]
fn sim_shows_a_labelled_sim_kv_row_and_no_kv_type_claim() {
    let t = buffer_text(&render_buffer(&golden_view(&fixture(), GlyphSet::Full), &Theme::huddy(), REF_COLS, REF_ROWS));
    assert!(t.contains("KV   : -- (SIM)"), "{t}");
    assert!(t.contains("TOKS : 1184 / 32768 (-- KV)"));
    assert!(!t.contains("36L") && !t.contains("FP16"), "no hard-coded model facts in SIM");
}

#[test]
fn no_engine_shows_dashes() {
    let t = screen(None);
    for want in ["KV   : --  ", "TOKS : -- / --  ", "| -- NATIVE", "CTX --/--", "WTS --G"] { assert!(t.contains(want), "missing {want:?}\n{t}"); }
    assert!(!t.contains("(FP16 KV)") && !t.contains("36L") && !t.contains("32K NATIVE"));
}

#[test]
fn mlx_row_comes_from_the_loaded_model_config() {
    let t = screen(Some((live("MLX", Some(mlx_info()), 247), false)));
    for want in ["KV   : 32L (8 KV) BF16 (MLX)", "TOKS : 247 / 262144 (BF16 KV)", "| 256K NATIVE", "CTX 247/256K", "WTS 2.8G", "CHAT :: Qwen3.5-4B-MLX-4bit", "GEN  : 55 tok | TURNS: 1"] {
        assert!(t.contains(want), "missing {want:?}\n{t}");
    }
}

#[test]
fn llamacpp_row_shows_its_kv_type_window_and_gguf_name() {
    let mut i = mlx_info();
    i.name = "Qwen3.5-4B-IQ4_XS".into();
    i.kv_type = "Q4_0".into();
    i.ctx_window = Some(8192);
    i.weights_bytes = Some(2_631_043_072 + 7_000_000);
    let t = screen(Some((live("LLAMA.CPP", Some(i), 247), false)));
    for want in ["KV   : 32L (8 KV) Q4_0 (LLAMA.CPP)", "TOKS : 247 / 8192 (Q4_0 KV)", "| 256K NATIVE", "CTX 247/8K", "WTS 2.5G", "CHAT :: Qwen3.5-4B-IQ4_XS"] {
        assert!(t.contains(want), "missing {want:?}\n{t}");
    }
    assert!(!t.contains("(MLX)") && !t.contains("FP16"));
}

#[test]
fn live_engine_without_readable_model_files_says_so() {
    let t = screen(Some((live("MLX", None, 0), false)));
    assert!(t.contains("KV   : -- (MLX)") && t.contains("(-- KV)") && t.contains("WTS --G"), "{t}");
}

#[test]
fn f2_hint_keys_open_the_app() {
    let mut ui = UiState { tab: Tab::Apps, focus: Focus::App, ..UiState::default() };
    assert!(launches_app(&ui, Action::Input('1')) && launches_app(&ui, Action::Submit));
    assert!(!launches_app(&ui, Action::Input('2')));
    ui.focus = Focus::Chat;
    assert!(!launches_app(&ui, Action::Submit), "Enter in chat focus submits the chat line");
}
