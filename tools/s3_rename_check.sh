#!/bin/bash
# S3 rename check (S3-RENAME-QWEN35): regenerate the goldens, diff every locked 128x40 file cell by cell,
# then run the lock gate (with the approvals file). Not self-gating; run through bm-gate.
set -u
cd "$(dirname "$0")/.."
export CARGO_TERM_COLOR=never PATH="$HOME/.cargo/bin:$PATH"
V=golden/verify/s3; mkdir -p "$V"
{
date '+started %Y-%m-%d %H:%M:%S %Z'
UPDATE_GOLDEN=1 cargo test --release -p swarmhud --test golden 2>&1 | grep -E "test result|panicked"; echo "update_golden=${PIPESTATUS[0]}"
tools/venv/bin/python3 tools/s2_lock_diff.py golden "$V/rename_lockdiff.json"; echo "lockdiff=$?"
cargo test --release -p swarmhud --test s2_lock_gate 2>&1 | grep -E "^test |test result|unapproved"; echo "lock_gate=${PIPESTATUS[0]}"
md5 -r golden/node01_*_128x40*.txt golden/idle/node01_*_128x40*.txt
date '+finished %Y-%m-%d %H:%M:%S %Z'
} 2>&1 | tee "$V/rename_check.log"
