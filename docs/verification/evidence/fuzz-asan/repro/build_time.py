import sys, time
for n in (5000, 10000, 20000):
    for f in (set, frozenset, dict.fromkeys, list):
        t = time.perf_counter(); f(range(n)); print(f.__name__, n, round(time.perf_counter()-t, 3), flush=True)
    t = time.perf_counter(); set(range(7, 7+n)); print("set from 7", n, round(time.perf_counter()-t, 3), flush=True)
    r = range(7, 7+n); t = time.perf_counter(); s = set()
    for i in r: s.add(i)
    print("add loop", n, round(time.perf_counter()-t, 3), flush=True)
