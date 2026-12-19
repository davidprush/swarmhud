//! S10a fit tests.
use swarmhud_fit::*;

const GB: u64 = 1 << 30;
fn hw(chip: &str, gb: u64) -> HwInputs { HwInputs { chip: Some(chip.into()), mem_total_bytes: gb * GB, mem_available_bytes: None, gpu_wired_limit_bytes: None } }
fn lvl(r: &NodeFitReport, id: &str) -> FitLevel { r.model(id).unwrap().level }

#[test]
fn levels_across_ram_sizes_at_32k() {
    let cfg = FitConfig::default();
    let want = [
        (8, FitLevel::NoFit, FitLevel::NoFit, FitLevel::NoFit),
        (16, FitLevel::Fits, FitLevel::NoFit, FitLevel::Tight),
        (24, FitLevel::Fits, FitLevel::Fits, FitLevel::Fits),
        (36, FitLevel::Fits, FitLevel::Fits, FitLevel::Fits),
        (64, FitLevel::Fits, FitLevel::Fits, FitLevel::Fits),
    ];
    for (gb, m4, m9, l4) in want {
        let r = assess("mac", &hw("Apple M2", gb), &cfg);
        assert_eq!(r.ctx_cap, 32_768);
        assert_eq!(lvl(&r, DEFAULT_MODEL), m4, "4B MLX at {gb} GB");
        assert_eq!(lvl(&r, OPT_IN_9B_MLX), m9, "9B MLX at {gb} GB");
        assert_eq!(lvl(&r, LLAMA_4B_IQ4XS), l4, "4B llama.cpp at {gb} GB");
        for m in &r.models { if m.engine != Engine::Strata { assert!(m.est_gb_32k.unwrap() <= m.peak_gb_32k.unwrap()); } }
    }
}

#[test]
fn smaller_context_reported_when_32k_does_not_fit() {
    let r = assess("air8", &hw("Apple M1", 8), &FitConfig::default());
    let m = r.model(DEFAULT_MODEL).unwrap();
    assert_eq!(m.level, FitLevel::NoFit);
    assert_eq!(m.largest_ctx, Some(8_192));
    assert!(m.advice.contains("up to 8K"));
    let r16 = assess("bm", &hw("Apple M1", 16), &FitConfig::default());
    assert_eq!(r16.model(OPT_IN_9B_MLX).unwrap().largest_ctx, Some(16_384));
}

#[test]
fn estimates_match_calibration() {
    let c = catalog(false);
    let m4 = &c[0];
    // 4B MLX: working set ~7.24 GiB at 32K, peak = measured 32K footprint 10,240 MiB (within 1 MiB).
    let peak = m4.peak_bytes(32_768).unwrap() as f64 / (1u64 << 20) as f64;
    assert!((peak - 10_240.0).abs() < 1.0, "peak {peak}");
    let l4 = &c[2];
    assert_eq!(l4.working_bytes(32_768).unwrap(), 5_953_415_488);
    assert_eq!(m4.working_bytes(1_280).unwrap(), 3_034_300_695 + 1_754_306_793 + 91_118 * 1_280);
}

#[test]
fn low_free_memory_or_wired_limit_changes_level() {
    let mut h = hw("Apple M1", 16);
    h.mem_available_bytes = Some(4 * GB);
    assert_eq!(lvl(&assess("m", &h, &FitConfig::default()), DEFAULT_MODEL), FitLevel::Tight);
    let mut h = hw("Apple M1", 16);
    h.gpu_wired_limit_bytes = Some(14 * GB);
    assert_eq!(lvl(&assess("m", &h, &FitConfig::default()), OPT_IN_9B_MLX), FitLevel::Fits);
    h.gpu_wired_limit_bytes = Some(0);
    assert_eq!(h.budget_bytes(), default_wired_limit(16 * GB));
    assert_eq!(default_wired_limit(64 * GB), 48 * GB);
}

#[test]
fn advisory_only_defaults_never_change_and_9b_stays_opt_in() {
    let cfg = FitConfig::default();
    let before = cfg.clone();
    let r = assess("big", &hw("Apple M3 Max", 64), &cfg);
    assert_eq!(cfg, before);
    assert_eq!(DEFAULT_MODEL, "mlx-community/Qwen3.5-4B-MLX-4bit");
    assert_eq!(CTX_CAP, 32_768);
    assert_eq!(r.default_model, DEFAULT_MODEL);
    assert_eq!(r.current_model, DEFAULT_MODEL);
    assert!(r.current_is_s3_default);
    let m9 = r.model(OPT_IN_9B_MLX).unwrap();
    assert_eq!(m9.level, FitLevel::Fits);
    assert!(m9.opt_in && m9.advice.contains("opt-in only, not enabled"));
    let on = FitConfig { model_9b_opt_in: true, ..FitConfig::default() };
    assert!(assess("big", &hw("Apple M3 Max", 64), &on).model(OPT_IN_9B_MLX).unwrap().advice.contains("opt-in (enabled)"));
    assert!(r.to_json().contains("\"advisory_only\":true"));
    let big = FitConfig { ctx_cap: 262_144, ..FitConfig::default() };
    assert_eq!(assess("big", &hw("Apple M3 Max", 64), &big).ctx_cap, 32_768);
}

#[test]
fn only_measured_speeds_are_reported() {
    let m1 = assess("botmachine", &hw("Apple M1", 16), &FitConfig::default());
    assert_eq!(m1.model(DEFAULT_MODEL).unwrap().measured_tok_s(), Some(14.11));
    assert_eq!(m1.model(LLAMA_4B_IQ4XS).unwrap().measured_tok_s(), Some(10.75));
    assert_eq!(m1.model(OPT_IN_9B_MLX).unwrap().measured_tok_s(), None);
    assert!(m1.model(DEFAULT_MODEL).unwrap().to_json().contains("\"measured_tok_s\":{\"4k\":18.01,\"32k\":14.11}"));
    for (chip, gb) in [("Apple M2", 16), ("Apple M1", 8), ("Apple M1 Pro", 16), ("Apple M4", 24)] {
        let r = assess("x", &hw(chip, gb), &FitConfig::default());
        for m in &r.models { assert!(m.measured.is_empty(), "{chip} {gb} {}", m.model); assert!(m.to_json().contains("\"measured_tok_s\":\"not measured\"")); }
    }
    let nochip = HwInputs { chip: None, ..hw("", 16) };
    assert!(assess("x", &nochip, &FitConfig::default()).models.iter().all(|m| m.measured.is_empty()));
}

#[test]
fn strata_only_when_enabled() {
    let off = assess("m", &hw("Apple M4 Pro", 48), &FitConfig::default());
    assert!(off.model(STRATA).is_none());
    assert_eq!(off.models.len(), 4);
    let cfg = FitConfig { strata_enabled: true, ..FitConfig::default() };
    for (gb, want) in [(16, FitLevel::NoFit), (24, FitLevel::Tight), (64, FitLevel::Fits)] {
        let r = assess("m", &hw("Apple M4 Pro", gb), &cfg);
        let s = r.model(STRATA).unwrap();
        assert_eq!(s.level, want, "strata {gb}");
        assert!(s.to_json().contains("\"est_gb_32k\":\"not estimated\""));
        assert!(s.measured.is_empty());
    }
}

#[test]
fn from_snapshot_uses_s2_shape() {
    let s = swarmhud_telemetry::Snapshot { chip: Some("Apple M1".into()), mem_total_bytes: Some(16 * GB), mem_used_bytes: Some(6 * GB), ..Default::default() };
    let h = HwInputs::from_snapshot(&s, None);
    assert_eq!(h.mem_available_bytes, Some(10 * GB));
    assert_eq!(h.mem_gb(), 16);
    assert_eq!(assess("bm", &h, &FitConfig::default()).available_gb, Some(10.0));
}

#[test]
fn matrix_nodes_by_models_for_1_2_3_4_6_nodes() {
    let fleet = [("alphapro", "Apple M1 Pro", 32), ("airhub", "Apple M2", 16), ("airclient", "Apple M1", 16), ("botmachine", "Apple M1", 16), ("n5", "Apple M1", 8), ("n6", "Apple M4 Max", 64)];
    for n in [1usize, 2, 3, 4, 6] {
        let reports: Vec<NodeFitReport> = fleet[..n].iter().enumerate().map(|(i, (h, c, g))| {
            let cfg = FitConfig { current_model: if i == 1 { OPT_IN_9B_MLX.into() } else { DEFAULT_MODEL.into() }, strata_enabled: i == 5, ..FitConfig::default() };
            assess(h, &hw(c, *g), &cfg)
        }).collect();
        let m = SwarmFitMatrix::build(&reports);
        assert_eq!(m.nodes.len(), n);
        assert_eq!(m.cells.len(), n);
        assert_eq!(m.models.len(), if n == 6 { 5 } else { 4 });
        assert!(m.cells.iter().all(|r| r.len() == m.models.len()));
        let mut sorted = m.nodes.clone(); sorted.sort(); assert_eq!(sorted, m.nodes);
        for (i, node) in m.nodes.iter().enumerate() {
            assert_eq!(m.on_default[i], node != "airhub", "{node}");
            let c = m.cells[i][0].as_ref().unwrap();
            assert_eq!(c.measured_tok_s.is_some(), node == "airclient" || node == "botmachine", "{node}");
        }
        let j = m.to_json();
        assert_eq!(j.matches('{').count(), j.matches('}').count());
        assert!(j.contains("not measured"));
        if n == 6 { assert!(j.contains("null")); }
    }
}

#[test]
fn json_escapes() {
    assert_eq!(json_str("a\"b\\c\nd\u{1}"), "\"a\\\"b\\\\c\\nd\\u0001\"");
}

#[test]
fn every_estimate_and_unmeasured_speed_is_labelled() {
    for (chip, gb) in [("Apple M1", 16), ("Apple M2", 24), ("Apple M1", 8)] {
        let cfg = FitConfig { strata_enabled: true, ..FitConfig::default() };
        let r = assess("x", &hw(chip, gb), &cfg);
        let j = r.to_json();
        assert!(j.contains("\"advisory_only\":true") && j.contains("\"memory_figures\":\"estimate\""));
        for m in &r.models {
            let mj = m.to_json();
            assert!(mj.contains("\"fit_basis\":\"estimate\"") && mj.contains("\"kv_cache_source\":\"estimate\""), "{mj}");
            if m.est_gb_32k.is_some() { assert!(mj.contains("\"memory_source\":\"estimate\"")); } else { assert!(mj.contains("\"memory_source\":\"not estimated\"")); }
            if m.measured.is_empty() {
                assert!(mj.contains("\"speed_status\":\"not measured\"") && mj.contains("\"measured_tok_s\":\"not measured\"") && mj.contains("\"speed_source\":\"none\""));
            } else {
                assert!(chip == "Apple M1" && gb == 16 && mj.contains("\"speed_status\":\"measured\"") && mj.contains("S3_BENCH_M1_REPORT.md"));
            }
        }
        let m9 = r.model(OPT_IN_9B_MLX).unwrap().to_json();
        assert!(m9.contains("\"speed_status\":\"not measured\"") && m9.contains("estimate: 4B MLX calibration"));
        let mx = SwarmFitMatrix::build(&[r]).to_json();
        assert!(mx.contains("\"advisory_only\":true") && mx.matches("\"memory_source\":\"estimate\"").count() == 5);
        assert_eq!(mx.matches("\"speed_status\":").count(), 5);
    }
}

#[test]
fn matrix_from_peer_json_equals_matrix_from_reports() {
    let fleet = [("alphapro", "Apple M1 Pro", 32), ("airhub", "Apple M2", 16), ("airclient", "Apple M1", 16), ("n6", "Apple M4 Max", 64)];
    let reports: Vec<NodeFitReport> = fleet.iter().enumerate().map(|(i, (h, c, g))| assess(h, &hw(c, *g), &FitConfig { strata_enabled: i == 3, ..FitConfig::default() })).collect();
    let jsons: Vec<String> = reports.iter().map(NodeFitReport::to_json).collect();
    assert_eq!(SwarmFitMatrix::from_report_jsons(&jsons).unwrap(), SwarmFitMatrix::build(&reports));
    assert!(SwarmFitMatrix::from_report_jsons(&["{}".to_string()]).is_none());
}
