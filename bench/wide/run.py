#!/usr/bin/env python3
"""Runs each bench/wide/*.cfl 10 times: best time, the spread between runs
(an unstable one shows a big one), and where the time goes (the runtime
routine or function with the most samples, from CORFLI_MAP and perf).

    python3 bench/wide/run.py CORFLI [names,...]
"""
import bisect, collections, os, re, statistics, subprocess, sys, tempfile, time

here = os.path.dirname(os.path.abspath(__file__))
corfli = sys.argv[1]
names = sys.argv[2].split(',') if len(sys.argv) > 2 else sorted(f[:-4] for f in os.listdir(here) if f.endswith('.cfl'))

def hot(exe, mapfile):
    m = []
    for l in open(mapfile):
        mm = re.match(r'^([0-9a-f]{6}) (.*)$', l.rstrip('\n'))
        if mm:
            m.append((int(mm.group(1), 16), mm.group(2)))
    m.sort()
    addrs = [a for a, _ in m]
    data = exe + '.perf'
    subprocess.run(['perf', 'record', '-q', '-o', data, exe], capture_output=True, cwd=os.path.dirname(exe))
    out = subprocess.run(['perf', 'script', '-i', data, '-F', 'ip'], capture_output=True, text=True).stdout
    agg = collections.Counter()
    n = 0
    for l in out.split():
        a = int(l, 16)
        n += 1
        if a > 0x7fffffffffff:
            agg['(kernel)'] += 1
            continue
        i = bisect.bisect_right(addrs, a - 0x400000 - 0xf0) - 1
        agg[m[i][1] if i >= 0 else '?'] += 1
    os.remove(data)
    return [(k, 100 * v / max(n, 1)) for k, v in agg.most_common(3)]

with tempfile.TemporaryDirectory() as tmp:
    print(f"{'program':11} {'best':>7} {'median':>7} {'spread':>7}  where the time goes")
    for n in names:
        exe = os.path.join(tmp, n)
        mapf = exe + '.map'
        with open(mapf, 'w') as mf:
            r = subprocess.run([corfli, 'build', os.path.join(here, n + '.cfl'), '-o', exe], stdout=mf, stderr=subprocess.STDOUT, env=dict(os.environ, CORFLI_MAP='1'))
        if r.returncode:
            print(n, 'build failed')
            continue
        ts = []
        for _ in range(10):
            s = time.perf_counter()
            subprocess.run([exe], capture_output=True, cwd=tmp)
            ts.append(time.perf_counter() - s)
        best, med = min(ts), statistics.median(ts)
        spread = (max(ts) - best) / best * 100
        h = ', '.join(f'{k} {p:.0f}%' for k, p in hot(exe, mapf))
        print(f'{n:11} {best:7.3f} {med:7.3f} {spread:6.0f}%  {h}', flush=True)
