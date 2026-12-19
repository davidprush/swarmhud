#!/usr/bin/env python3
"""S3 M1 supplemental benchmark (BotMachine M1 16 GB). Same method and helpers as tools/s3_bench_m1.py.
Cases: (1) llama.cpp 10-min sustained run, same method as the MLX run; (2) llama.cpp 64K fill;
(3) MLX 64K fill, guarded: pre-check for headroom, abort if swap > 0 MB or system memory > 15 GB (15000 MB).
Hard script cap 33 min. Writes golden/verify/s3_bench/supp_progress.jsonl and supp_raw_results.json after every case."""
import json, os, sys, time, threading, signal, statistics as st
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import s3_bench_m1 as B

OUT = B.OUT
# --- output isolation (fix, Dec 17 2026) -------------------------------------------------------------
# Importing s3_bench_m1 shares its helpers, and B.start_server() calls B.progress(), which appends to the
# MAIN run's progress.jsonl and rewrites the MAIN run's raw_results.json. Redirect those helpers to the
# supplemental files, and refuse any write/rename/delete of the main-run files at the Python level.
MAIN_FILES = {os.path.realpath(os.path.join(OUT, n)) for n in ("raw_results.json", "raw_results.json.tmp", "progress.jsonl")}
def _check_write(path, mode=""):
    try: rp = os.path.realpath(os.fspath(path))
    except TypeError: return
    if rp in MAIN_FILES and (mode == "" or any(c in mode for c in "wax+")):
        raise PermissionError(f"s3_bench_m1_supp: refusing to modify main-run file {rp}")
_builtin_open = open
def _guarded_open(file, mode="r", *a, **k):
    _check_write(file, mode); return _builtin_open(file, mode, *a, **k)
import builtins, io
builtins.open = _guarded_open
io.open = _guarded_open
_os_replace, _os_rename, _os_remove, _os_unlink = os.replace, os.rename, os.remove, os.unlink
def _g_replace(src, dst, *a, **k): _check_write(dst); return _os_replace(src, dst, *a, **k)
def _g_rename(src, dst, *a, **k): _check_write(src); _check_write(dst); return _os_rename(src, dst, *a, **k)
def _g_remove(path, *a, **k): _check_write(path); return _os_remove(path, *a, **k)
def _g_unlink(path, *a, **k): _check_write(path); return _os_unlink(path, *a, **k)
os.replace, os.rename, os.remove, os.unlink = _g_replace, _g_rename, _g_remove, _g_unlink
B.DEADLINE = B.T0 + 33 * 60
RESERVE = 75
SUPP = {"meta": {}, "cases": [], "sustained": {}, "skipped": [], "events": [], "server_starts": [], "guard": {}}
LOCK = threading.Lock()
def save():
    with LOCK:
        tmp = os.path.join(OUT, "supp_raw_results.json.tmp")
        with open(tmp, "w") as f: json.dump(SUPP, f, indent=1)
        os.replace(tmp, os.path.join(OUT, "supp_raw_results.json"))
def progress(kind, rec):
    with open(os.path.join(OUT, "supp_progress.jsonl"), "a") as f:
        f.write(json.dumps({"t": B.now(), "elapsed_s": B.el(), "kind": kind, **rec}) + "\n")
    save()
def event(msg):
    SUPP["events"].append({"t": B.now(), "elapsed_s": B.el(), "msg": msg}); progress("event", {"msg": msg}); print(f"[{B.el():7.1f}s] {msg}", flush=True)
def left(): return B.DEADLINE - time.time()
def _b_progress(kind, rec):  # replaces B.progress: supplemental files only
    progress("helper_" + kind, rec)
def _b_save():  # replaces B.save: supplemental files only
    save()
B.progress = _b_progress
B.save = _b_save

def deadline_guard():
    while True:
        time.sleep(1)
        if time.time() >= B.DEADLINE:
            try: event("HARD SCRIPT CAP (33 min) reached: killing servers and exiting")
            except Exception: pass
            for p in B.SERVERS:
                try: os.killpg(p.pid, signal.SIGKILL)
                except Exception: pass
            SUPP["meta"]["deadline_hit"] = True; SUPP["meta"]["ended"] = B.now(); save(); os._exit(3)

def mem_snapshot():
    used, wired = B.vm_used_mb()
    return {"t": B.now(), "sys_used_mb": used, "wired_mb": wired, "swap_used_mb": B.swap_mb()}

# ---------------- (1) llama.cpp sustained ----------------
def sustained(engine, port, pid, want_s=600):
    event(f"{engine} sustained start, planned {want_s}s"); t0 = time.time(); it = []; i = 0
    while time.time() - t0 < want_s - 5 and left() > RESERVE + 10:
        i += 1; ta = time.time()
        try: r = B.chat(port, [{"role": "user", "content": B.doc(1024, salt=1000 + i)}], 256, False, timeout=max(10, min(300, left() - RESERVE)))
        except Exception as e: r = {"error": repr(e)[:200]}
        tb = time.time()
        rec = {"i": i, "t_rel_s": round(ta - t0, 1), "minute": int((ta - t0) // 60), "prefill_tps": r.get("prefill_tps"), "decode_tps": r.get("decode_tps"),
               "prompt_tokens": r.get("prompt_tokens"), "cached_tokens": r.get("cached_tokens"), "completion_tokens": r.get("completion_tokens"),
               "wall_s": r.get("wall_s"), "error": r.get("error"), "mem": B.SAMP.window(ta, tb, pid)}
        it.append(rec); progress("sustained_iter", {"engine": engine, **rec})
    t1 = time.time(); mins = {}
    for x in it:
        if x["prefill_tps"] and x["decode_tps"]: mins.setdefault(x["minute"], []).append(x)
    per = []
    for m in sorted(mins):
        xs = mins[m]; a = t0 + m * 60
        per.append({"minute": m + 1, "n": len(xs), "prefill_tps_median": round(st.median(x["prefill_tps"] for x in xs), 2),
                    "decode_tps_median": round(st.median(x["decode_tps"] for x in xs), 2), "mem": B.SAMP.window(a, a + 60, pid)})
    s = {"engine": engine, "planned_s": want_s, "actual_s": round(t1 - t0, 1), "iterations": len(it), "errors": sum(1 for x in it if x["error"]),
         "per_minute": per, "mem": B.SAMP.window(t0, t1, pid), "therm_end": B.therm(), "complete_10min": (t1 - t0) >= 590}
    if len(per) >= 2:
        f, l = per[0], per[-1]
        s["drift_decode_pct"] = round((l["decode_tps_median"] - f["decode_tps_median"]) / f["decode_tps_median"] * 100, 2)
        s["drift_prefill_pct"] = round((l["prefill_tps_median"] - f["prefill_tps_median"]) / f["prefill_tps_median"] * 100, 2)
    SUPP["sustained"][engine] = s; progress("sustained_summary", s)
    event(f"{engine} sustained done: {len(it)} iters in {t1-t0:.0f}s, drift decode {s.get('drift_decode_pct')}%")

# ---------------- 64K fill ----------------
def fill64(engine, port, p, guard=None):
    target = 65536; d = B.doc(target, salt=11)
    est_s = target / 140.0 * 1.2 + 128 / 8.0 + 10
    if left() - RESERVE < est_s:
        rec = {"engine": engine, "case": "ctx_64K", "reason": f"skipped: estimated {est_s:.0f}s > {left()-RESERVE:.0f}s left before the cap reserve"}
        SUPP["skipped"].append(rec); progress("skip", rec); return None
    t = time.time(); la = os.getloadavg(); box = {}
    def req():
        try: box["r"] = B.chat(port, [{"role": "user", "content": d}], 128, False, timeout=max(10, left() - RESERVE))
        except Exception as e: box["r"] = {"error": repr(e)[:300]}
    th = threading.Thread(target=req, daemon=True); th.start()
    trig = None; peak_sys = 0.0; peak_swap = 0.0; polls = 0
    while th.is_alive():
        m = mem_snapshot(); polls += 1
        peak_sys = max(peak_sys, m["sys_used_mb"]); peak_swap = max(peak_swap, m["swap_used_mb"] or 0)
        if guard is not None and ((m["swap_used_mb"] or 0) > 0 or m["sys_used_mb"] > 15000):
            trig = {**m, "polls": polls, "request_elapsed_s": round(time.time() - t, 1)}; break
        time.sleep(0.5)
    if trig:
        event(f"{engine} 64K guard triggered: {trig}; killing server")
        B.stop_server(p); th.join(30)
        rec = {"engine": engine, "case": "ctx_64K", "target_tokens": target, "result": "does not fit", "trigger": trig,
               "peak_sys_used_polled_mb": peak_sys, "peak_swap_polled_mb": peak_swap, "mem": B.SAMP.window(t, time.time(), p.pid),
               "partial_response": box.get("r")}
        SUPP["cases"].append(rec); progress("case", rec); return rec
    th.join()
    t1 = time.time(); r = box.get("r", {"error": "no response"})
    rec = {"engine": engine, "case": "ctx_64K", "think": False, "max_tokens": 128, "target_tokens": target, "cache_state": "cold",
           "start": time.strftime("%H:%M:%S", time.localtime(t)), "elapsed_s": B.el(), **r, "mem": B.SAMP.window(t, t1, p.pid),
           "guard_polls": polls, "peak_sys_used_polled_mb": peak_sys, "peak_swap_polled_mb": peak_swap, "load_start": la, "load_end": os.getloadavg(), "therm": B.therm()}
    if guard is not None and rec.get("error"): rec["result"] = "error"
    elif not rec.get("error"): rec["result"] = "completed"
    if len(rec.get("content") or "") > 600: rec["content"] = rec["content"][:600] + "...[cut]"
    SUPP["cases"].append(rec); progress("case", rec)
    print(f"[{B.el():7.1f}s] {engine} ctx_64K pt={rec.get('prompt_tokens')} prefill={rec.get('prefill_tps')} decode={rec.get('decode_tps')} "
          f"ttft={rec.get('ttft_s')} rss={rec['mem']['peak_rss_mb']} fp={rec['mem']['peak_footprint_mb']} sys={rec['mem']['peak_sys_used_mb']} "
          f"swapd={rec['mem']['swap_delta_mb']} err={rec.get('error')}", flush=True)
    return rec

def main():
    SUPP["meta"] = {"started": B.now(), "cap": time.strftime("%H:%M:%S %Z", time.localtime(B.DEADLINE)),
                    "gate": os.environ.get("BM_GATE_HELD_LEVEL", "?") + ":" + os.environ.get("BM_GATE_HELD", "?"),
                    "swap_start_mb": B.swap_mb(), "load_start": os.getloadavg(), "therm_start": B.therm(), "idle_before": mem_snapshot()}
    save(); B.SAMP.start(); threading.Thread(target=deadline_guard, daemon=True).start()
    event("llama.cpp phase")
    lp = B.start_server("llamacpp", [B.LSRV, "-m", B.GGUF, "--host", "127.0.0.1", "--port", "18431", "-ngl", "99", "-c", "262144", "-fa", "on",
                                     "-ctk", "q4_0", "-ctv", "q4_0", "--jinja", "--no-webui", "-np", "1"], 18431, "supp_llama_server.log", 240)
    if lp:
        try: B.chat(18431, [{"role": "user", "content": "Say OK."}], 8, False, 60)
        except Exception as e: event(f"warmup error {e!r}")
        if left() - RESERVE >= 620: sustained("llamacpp", 18431, lp.pid)
        else:
            SUPP["skipped"].append({"engine": "llamacpp", "case": "sustained", "reason": "not enough time"}); progress("skip", SUPP["skipped"][-1])
        fill64("llamacpp", 18431, lp)
    else: event("llama-server failed to start")
    B.stop_server(lp); event("llama.cpp stopped"); time.sleep(5)

    # (3) MLX 64K, guarded by a pre-check
    prev = json.load(open(os.path.join(OUT, "raw_results.json")))
    if not prev.get("cases") or not any(x.get("engine") == "mlx" for x in prev.get("server_starts", [])):
        # fall back to the main run's progress.jsonl (opened read-only), which holds the same case records
        pc, ps = [], []
        with open(os.path.join(OUT, "progress.jsonl")) as f:
            for line in f:
                try: x = json.loads(line)
                except Exception: continue
                t = str(x.get("t", ""))
                if not any(t.startswith("2026-12-17 03:" + m) for m in ("1", "2", "3", "4")): continue
                if x.get("kind") == "case": pc.append(x)
                elif x.get("kind") == "server_start": ps.append(x)
        prev = {"cases": pc or prev.get("cases", []), "server_starts": ps or prev.get("server_starts", [])}
    def peak(case, think):
        return [c["mem"]["peak_sys_used_mb"] for c in prev["cases"] if c["engine"] == "mlx" and c["case"] == case and c["think"] == think][0]
    try:
        p4, p32 = peak("ctx_4K", False), peak("ctx_32K", False)
        loaded = [x for x in prev["server_starts"] if x.get("engine") == "mlx"][0]["mem"]["peak_sys_used_mb"]
        p32on = peak("ctx_32K", True)
    except (IndexError, KeyError, TypeError) as e:
        rec = {"engine": "mlx", "case": "ctx_64K", "target_tokens": 65536, "result": "does not fit",
               "reason": f"skipped: pre-check inputs from the main run are missing ({e!r}); not attempted"}
        SUPP["cases"].append(rec); progress("case", rec); return
    growth = round(p32 - p4, 1)              # measured system-memory growth from a 4K to a 32K fill (+28,714 prompt tokens)
    idle = mem_snapshot()
    projected = round(idle["sys_used_mb"] + (p32 - loaded) + growth, 1)
    pre = {"idle_now": idle, "prev_mlx_4K_off_peak_sys_mb": p4, "prev_mlx_32K_off_peak_sys_mb": p32,
           "prev_mlx_32K_on_peak_sys_mb": p32on, "measured_growth_4K_to_32K_mb": growth,
           "prev_mlx_loaded_idle_sys_mb": loaded,
           "projected_64K_sys_mb_linear": projected, "limit_sys_mb": 15000,
           "rule": "attempt only if swap is 0 MB and projected 64K system memory (idle now + measured loaded-idle->32K rise + measured 4K->32K growth) <= 15000 MB"}
    pre["attempt"] = (idle["swap_used_mb"] or 0) == 0 and projected <= 15000
    SUPP["guard"]["precheck"] = pre; progress("precheck", pre)
    event(f"MLX 64K pre-check: {pre}")
    if not pre["attempt"]:
        rec = {"engine": "mlx", "case": "ctx_64K", "target_tokens": 65536, "result": "does not fit", "reason": "skipped by pre-check (not attempted)", "precheck": pre}
        SUPP["cases"].append(rec); progress("case", rec); return
    mp = B.start_server("mlx", [B.PY, "-m", "mlx_lm", "server", "--model", B.MLX_ID, "--host", "127.0.0.1", "--port", "18430"], 18430, "supp_mlx_server.log")
    if mp:
        try: B.chat(18430, [{"role": "user", "content": "Say OK."}], 8, False, 60)
        except Exception as e: event(f"warmup error {e!r}")
        fill64("mlx", 18430, mp, guard=True)
    B.stop_server(mp); event("MLX stopped")

if __name__ == "__main__":
    rc = 0
    try: main()
    except Exception as e: rc = 1; event(f"ERROR {e!r}")
    finally:
        for p in B.SERVERS: B.stop_server(p)
        B.SAMP.stop = True; SUPP["meta"]["ended"] = B.now(); SUPP["meta"]["total_s"] = B.el(); SUPP["meta"]["swap_end_mb"] = B.swap_mb()
        SUPP["server_starts"] = B.RES["server_starts"]; save()
        print("DONE total_s", B.el(), flush=True)
    sys.exit(rc)
