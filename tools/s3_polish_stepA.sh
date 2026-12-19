#!/bin/bash
# S3 polish step A: release build, regenerate the working goldens (golden/*.txt, golden/idle/), all tests, the lock
# gate BEFORE re-locking (must pass with only the logged S3-KV-LABEL / S3-POLISH-* cells) and the per-file cell diff.
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
V=golden/verify/s3_polish; mkdir -p $V
cargo build --release 2>&1 | tail -2
UPDATE_GOLDEN=1 cargo test --release -p swarmhud --test golden 2>&1 | grep "test result"
cargo test --release 2>&1 | tee $V/test_pre_relock.log | grep -E "^test result|FAILED|panicked" | sort | uniq -c
grep -cE "^test .* ok$" $V/test_pre_relock.log | sed 's/^/tests_ok=/'
echo "== lock gate before re-lock"
cargo test --release -p swarmhud --test s2_lock_gate 2>&1 | tee $V/lock_gate_pre_relock.log | grep -E "^test |test result|unapproved"
echo "== per-file changed cells vs golden/s2_locked"
tools/venv/bin/python3 - <<'PY' | tee $V/lockdiff_pre_relock.txt
import os
os.chdir('golden')
def grid(p, styles):
    t = open(p).read().split('\n')
    return t[t.index('--')+1:] if styles else t
tot = 0
for pre, src in (('', ''), ('idle_', 'idle/')):
    for th in ('huddy', 'matrix', 'fault'):
        for b in ('', '_basic'):
            n = f'node01_{th}_128x40{b}'
            cells = {}
            for ext, st in (('txt', False), ('styles.txt', True)):
                a, c = grid(f's2_locked/{pre}{n}.{ext}', st), grid(f'{src}{n}.{ext}', st)
                for y in range(max(len(a), len(c))):
                    la, lc = (a[y] if y < len(a) else ''), (c[y] if y < len(c) else '')
                    for x in range(max(len(la), len(lc))):
                        if (la[x:x+1]) != (lc[x:x+1]): cells.setdefault(y, set()).add(x)
            rows = {y: (min(v), max(v), len(v)) for y, v in sorted(cells.items())}
            k = sum(len(v) for v in cells.values()); tot += k
            print(f'{pre}{n}: {k} cells', ' '.join(f'row{y}:cols{a}-{b}({c})' for y, (a, b, c) in rows.items()))
print('total', tot)
PY
