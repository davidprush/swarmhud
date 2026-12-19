#!/usr/bin/env python3
"""Render the raw tables of golden/verify/s3_bench/raw_results.json as Markdown (stdout). Numbers are copied, not derived,
except medians/peaks over the recorded samples, which are labelled."""
import json, os, sys, statistics as st
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
R = json.load(open(os.path.join(ROOT, "golden/verify/s3_bench/raw_results.json")))
f = lambda v, d="-": d if v is None else v
print("### Server starts\n\n| engine | ready | load s | args (tail) | peak footprint MB at load |\n|---|---|---|---|---|")
for s in R["server_starts"]:
    print(f"| {s['engine']} | {s['ready']} | {s['load_s']} | {' '.join(s['cmd'][3:])[:120]} | {f(s['mem']['peak_footprint_mb'])} |")
print("\n### Context matrix (prefill and decode measured separately)\n")
print("| engine | ctx | thinking | cache | prompt tok | cached tok | evaluated tok | prefill tok/s | decode tok/s | gen tok | finish | TTFT s | wall s | client prefill / decode tok/s | peak RSS MB | peak footprint MB | peak sys used MB | swap before / peak / delta MB | timing source |")
print("|" + "---|" * 19)
for c in R["cases"]:
    if not c["case"].startswith("ctx_"): continue
    m = c.get("mem", {})
    print(f"| {c['engine']} | {c.get('ctx_label')} | {'ON' if c['think'] else 'OFF'} | {c.get('cache_state')} | {f(c.get('prompt_tokens'))} | {f(c.get('cached_tokens'))} | "
          f"{f(c.get('prompt_tokens_evaluated'))} | {f(c.get('prefill_tps'))} | {f(c.get('decode_tps'))} | {f(c.get('completion_tokens'))} | {f(c.get('finish'))} | "
          f"{f(c.get('ttft_s'))} | {f(c.get('wall_s'))} | {f(c.get('client_prefill_tps'))} / {f(c.get('client_decode_tps'))} | {f(m.get('peak_rss_mb'))} | "
          f"{f(m.get('peak_footprint_mb'))} | {f(m.get('peak_sys_used_mb'))} | {f(m.get('swap_before_mb'))} / {f(m.get('swap_peak_mb'))} / {f(m.get('swap_delta_mb'))} | "
          f"{'server' if c.get('server_timings') else 'client'} |" + (f" ERROR {c['error']}" if c.get("error") else ""))
    st_ = c.get("server_timings")
    if st_ and st_.get("draft_n"): print(f"|  | spec-decode | | | | | | | | | | | | draft {st_['draft_n']} accepted {st_['draft_n_accepted']} = {st_['draft_n_accepted']/st_['draft_n']:.3f} | | | | | |")
print("\n### Quant-quality eval (temperature 0, seed 42; same prompts and scorer on both engines)\n")
print("| eval | " + " | ".join(f"{e} think {t}" for e in ("mlx", "llamacpp") for t in ("OFF", "ON")) + " |\n|---|---|---|---|---|")
names = []
for c in R["cases"]:
    if c.get("eval") and c["eval"] not in names: names.append(c["eval"])
tot = {}
for n in names:
    row = []
    for e in ("mlx", "llamacpp"):
        for t in (False, True):
            cs = [c for c in R["cases"] if c.get("eval") == n and c["engine"] == e and c["think"] == t]
            if not cs: row.append("not run"); continue
            c = cs[-1]; ok = c.get("eval_pass"); tot.setdefault((e, t), [0, 0]); tot[(e, t)][1] += 1; tot[(e, t)][0] += 1 if ok else 0
            row.append(f"{'PASS' if ok else 'FAIL'} ({c.get('completion_tokens')} tok, {c.get('finish')})")
    print(f"| {n} | " + " | ".join(row) + " |")
print("| **score** | " + " | ".join((f"{tot[(e,t)][0]}/{tot[(e,t)][1]}" if (e, t) in tot else "not run") for e in ("mlx", "llamacpp") for t in (False, True)) + " |")
skipped_evals = [s for s in R["skipped"] if str(s.get("case", "")).startswith("eval_")]
if skipped_evals: print(f"\nSkipped eval cases (deadline guard): " + ", ".join(f"{s['engine']} {s['case']} think={s.get('think')}" for s in skipped_evals))
print("\n### Sustained runs\n")
for e, s in R["sustained"].items():
    print(f"**{e}**: planned {s['planned_s']} s, actual {s['actual_s']} s, {s['iterations']} requests (~1K-token unique prompt, 256 max new tokens, thinking OFF), errors {s['errors']}, "
          f"full 10 min: {s['complete_10min']}. Decode drift first->last minute: {s.get('drift_decode_pct')} %, prefill drift: {s.get('drift_prefill_pct')} %. "
          f"Peak footprint {s['mem']['peak_footprint_mb']} MB, peak sys used {s['mem']['peak_sys_used_mb']} MB, swap delta {s['mem']['swap_delta_mb']} MB. Thermal at end: {s['therm_end']}\n")
    print("| minute | requests | prefill tok/s (median) | decode tok/s (median) | peak footprint MB | swap peak MB |\n|---|---|---|---|---|---|")
    for p in s["per_minute"]:
        print(f"| {p['minute']} | {p['n']} | {p['prefill_tps_median']} | {p['decode_tps_median']} | {f(p['mem']['peak_footprint_mb'])} | {f(p['mem']['swap_peak_mb'])} |")
    print()
print("### Skipped (deadline guard or not applicable)\n")
for s in R["skipped"]: print(f"- {s['engine']} {s['case']}" + (f" think={s['think']}" if 'think' in s else "") + f": {s['reason']}")
print("\n### Events\n"); [print(f"- {e['t']} (+{e['elapsed_s']} s) {e['msg']}") for e in R["events"]]
m = R["meta"]; print(f"\nmeta: started {m.get('started')}, ended {m.get('ended')}, total {m.get('total_s')} s, gate {m.get('gate')}, deadline {m.get('deadline')}, deadline_hit {m.get('deadline_hit', False)}, swap start/end {m.get('swap_start_mb')}/{m.get('swap_end_mb')} MB, llama ctx allocated {m.get('llama_ctx_allocated')}")
