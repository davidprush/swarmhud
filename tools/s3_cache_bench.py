#!/usr/bin/env python3
"""S3 prompt-cache benchmark for mlx-lm (token-exact reuse). Usage: python tools/s3_cache_bench.py REPO OUT.json
Turn 1 fills a prompt cache; turn 2 feeds only the new tokens (the last generated token plus the next user
turn) into that cache. Compared with a cold prefill of the same full token sequence. Times are wall-clock to
the first new token (max_tokens=1), median of 3."""
import json, sys, time, statistics as st
import mlx.core as mx
from mlx_lm import load, stream_generate
from mlx_lm.models.cache import make_prompt_cache

repo, out = sys.argv[1], sys.argv[2]
model, tok = load(repo)
DOC = ("SwarmHUD is a terminal app for a small swarm of Macs. Each node runs a local model, reports telemetry, "
       "signs every message with HMAC, and can hot-swap a repaired component into an A/B slot after testing it. ") * 22
p1 = tok.apply_chat_template([{"role": "user", "content": DOC + "\nWhat does a node report?"}], add_generation_prompt=True, tokenize=False, enable_thinking=False)
ids1 = tok.encode(p1)
cache = make_prompt_cache(model)
gen = [r.token for r in stream_generate(model, tok, ids1, max_tokens=64, prompt_cache=cache)]
suffix = [gen[-1]] + tok.encode("<|im_end|>\n<|im_start|>user\nAnd how are messages protected?<|im_end|>\n<|im_start|>assistant\n", add_special_tokens=False)
full = ids1 + gen + suffix[1:]
offsets = sorted({getattr(c, "offset", None) for c in cache if getattr(c, "offset", None) is not None})

def first_token_s(prompt, c):
    t = time.perf_counter()
    for _ in stream_generate(model, tok, prompt, max_tokens=1, prompt_cache=c): pass
    return time.perf_counter() - t

warm, cold = [], []
for i in range(3):
    if i:  # rebuild an identical turn-1 cache (greedy decoding gives the same tokens)
        cache = make_prompt_cache(model)
        g2 = [r.token for r in stream_generate(model, tok, ids1, max_tokens=64, prompt_cache=cache)]
        assert g2 == gen, "turn 1 not reproducible"
    warm.append(first_token_s(suffix, cache))
    cold.append(first_token_s(full, make_prompt_cache(model)))
res = {"repo": repo, "turn1_prompt_tokens": len(ids1), "turn1_generated": len(gen), "kv_offsets_after_turn1": offsets,
       "turn2_full_tokens": len(full), "turn2_new_tokens_fed": len(suffix),
       "warm_first_token_s": [round(x, 3) for x in warm], "cold_first_token_s": [round(x, 3) for x in cold],
       "warm_median_s": round(st.median(warm), 3), "cold_median_s": round(st.median(cold), 3)}
res["speedup"] = round(res["cold_median_s"] / res["warm_median_s"], 1) if res["warm_median_s"] else None
json.dump(res, open(out, "w"), indent=1)
print(json.dumps(res))
