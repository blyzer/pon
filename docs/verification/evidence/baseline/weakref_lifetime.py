import gc, weakref
class O: pass
fired = []
def make():
    o = O()
    weakref.ref(o, lambda r: fired.append(1))   # the reference itself is dropped at once
make()
for i in range(4): gc.collect()
print("callback of a dropped weakref fired:", bool(fired))
o = O(); r = weakref.ref(o)
def big(n):
    for i in range(n): weakref.ref(o)
import resource
big(100000); a = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
for i in range(3): gc.collect()
big(400000); b = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
print("KiB per 100k dropped weakrefs:", (b - a) // 4, "count", weakref.getweakrefcount(o))
class R:
    def __del__(self): global k; k = self
k = None
x = R(); wr = weakref.ref(x); x.me = x; del x
for i in range(4): gc.collect()
print("resurrected:", k is not None, "weakref still valid:", wr() is not None)
