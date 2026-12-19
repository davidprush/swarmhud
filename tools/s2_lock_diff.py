
import os, sys, json
G = sys.argv[1]
def styles(p):
    t = open(p).read().split('\n')
    i = t.index('--'); leg = {}
    for l in t[:i]:
        if l.strip(): k, v = l.split(' ', 1); leg[k] = v
    return [[leg.get(c, '?'+c) for c in row] for row in t[i+1:] if row != '' or False]
def txt(p): return [list(r) for r in open(p).read().split('\n')]
res = {}
for theme in ['huddy','matrix','fault']:
  for suf in ['', '_basic']:
    for idle in [False, True]:
      name = f"node01_{theme}_128x40{suf}"
      lk = os.path.join(G, 's2_locked', ('idle_' if idle else '') + name)
      cur = os.path.join(G, 'idle' if idle else '', name)
      a, b = txt(lk + '.txt'), txt(cur + '.txt'); sa, sb = styles(lk + '.styles.txt'), styles(cur + '.styles.txt')
      rows = {}
      for y in range(max(len(a), len(b))):
        ra = a[y] if y < len(a) else []; rb = b[y] if y < len(b) else []
        qa = sa[y] if y < len(sa) else []; qb = sb[y] if y < len(sb) else []
        for x in range(max(len(ra), len(rb), len(qa), len(qb))):
          ga = ra[x] if x < len(ra) else None; gb = rb[x] if x < len(rb) else None
          s1 = qa[x] if x < len(qa) else None; s2 = qb[x] if x < len(qb) else None
          if ga != gb or s1 != s2: rows.setdefault(y, []).append(x)
      res[('idle_' if idle else '') + name] = {'cells': sum(len(v) for v in rows.values()), 'rows': {y: [min(v), max(v), len(v)] for y, v in rows.items()}}
json.dump(res, open(sys.argv[2], 'w'), indent=1)
for k, v in res.items(): print(k, v['cells'], {y: tuple(r) for y, r in v['rows'].items()})
