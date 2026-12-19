#!/bin/bash
# S3-POLISH-2..5 (David approved at 7:52 PM ET): before shots with the current binary, build, regenerate working
# goldens, all tests, lock gate BEFORE re-lock (only logged cells), re-lock (backup s2_locked_prev_s3polish2) only if
# the gate passed, full s2_verify, PTY click-through, after shots. Not self-gating: run through bm-gate once.
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
V=golden/verify/s3_polish2; mkdir -p $V
echo "== before shots (binary built before the edits)"
ls -l target/release/swarmhud | awk '{print $6,$7,$8}'
SHOTS_SET=s3_polish2 tools/s3_polish_shots.sh before 2>&1 | tail -1
echo "== build + goldens + tests"
cargo build --release 2>&1 | tail -1
UPDATE_GOLDEN=1 cargo test --release -p swarmhud --test golden 2>&1 | grep "test result"
cargo test --release 2>&1 > $V/test_pre_relock.log; grep -cE "^test .* ok$" $V/test_pre_relock.log | sed 's/^/tests_ok=/'; grep -E "FAILED|panicked" $V/test_pre_relock.log | head
echo "== lock gate before re-lock"
cargo test --release -p swarmhud --test s2_lock_gate > $V/lock_gate_pre_relock.log 2>&1; G=$?
grep -E "test result|unapproved" $V/lock_gate_pre_relock.log; echo "gate_exit=$G"
sed -n '/^tools\/venv\/bin\/python3 - <<.PY.$/,/^PY$/p' tools/s3_polish_stepA.sh | sed '1d;$d' > tmp/lockdiff.py
tools/venv/bin/python3 tmp/lockdiff.py | tee $V/lockdiff_pre_relock.txt | tail -13
[ $G -eq 0 ] || { echo "GATE FAILED: no re-lock"; exit 1; }
echo "== re-lock"
tools/s2_relock.sh s3polish2 "S3-POLISH-2..5 (David approved 7:52 PM ET, Dec 16)" > $V/relock.log 2>&1; head -1 $V/relock.log
tools/venv/bin/python3 - <<'PY'
import re
p='golden/approved_changes.toml'; s=open(p).read(); out=[]
for blk in s.split('[[change]]'):
    m=re.search(r'id = "([^"]+)"', blk)
    if m and m.group(1).startswith('S3-POLISH-') and 'relocked' not in blk:
        blk=blk.replace('date = "2026-12-16"\n','date = "2026-12-16"\nrelocked = "2026-12-16"\n',1)
    out.append(blk)
open(p,'w').write('[[change]]'.join(out))
print(open(p).read().count('relocked = "2026-12-16"'), 'relocked entries')
PY
(cd golden/s2_locked && shasum -a 256 -c MANIFEST.sha256 | grep -c ': OK$' | sed 's/^/manifest_ok=/')
echo "== s2_verify"
tools/s2_verify.sh > $V/s2_verify.log 2>&1; echo "s2_verify exit=$?"; tail -9 $V/s2_verify.log; grep -E "^test result|unapproved" golden/verify/s2/lock_gate.log
echo "== click-through"
tools/s3_pty_clickthrough.sh > $V/clickthrough.log 2>&1; echo "clickthrough exit=$?"; tail -1 $V/clickthrough.log
echo "== after shots"
SHOTS_SET=s3_polish2 tools/s3_polish_shots.sh after 2>&1 | tail -1
echo "== leftovers"; pgrep -fl "llama-server|mlx_lm|target/release/swarmhud|tmux-s3" || echo "none left"
