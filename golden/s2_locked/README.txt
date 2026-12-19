LOCKED S2 BASELINE (128x40). Approved by David P. Rush on 2026-12-16 at 17:08 EST (round-2 GPU panel render).
24 files: load fixture (node01_*) and idle fixture (idle_node01_*), HUDdy / Matrix / Fault, full and basic glyphs,
text (.txt) and per-cell styles (.styles.txt). MANIFEST.sha256 holds their SHA-256 sums.
Gate: crates/app/tests/s2_lock_gate.rs (part of cargo test and tools/s2_verify.sh). A 128x40 render that differs in
any cell fails unless the cells are covered by golden/approved_changes.toml. Never edit these files; UPDATE_GOLDEN
does not touch them. The 128x44 golden is not locked.

RE-LOCKED 2026-12-16 17:53 EST: S3-RENAME-QWEN35 (Qwen3-4B -> Qwen3.5-4B, David approved Dec 16 5:48 PM ET). 319 cells per file, all inside the 8 approved row regions; gate passed with only those cells before the re-lock. Previous lock kept in golden/s2_locked_prev_s3rename/.

RE-LOCKED 2026-12-16 19:32 EST: S3-KV-LABEL + S3-POLISH-1 (David approved 7:16 PM / 7:17 PM ET, Dec 16)

RE-LOCKED 2026-12-16 20:02 EST: S3-POLISH-2..5 (David approved 7:52 PM ET, Dec 16)
