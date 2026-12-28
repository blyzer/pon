import gc, weakref
class B(dict): pass
class A:
    def __init__(self, r): self.r = r; self.me = self
    def __del__(self):
        global kept
        kept = self.r()
kept = None
def make():
    b = B(); b["k" + str(1)] = [1, 2]; b["me"] = b
    a = A(weakref.ref(b))
make()
for i in range(2): gc.collect()
print("kept is None:", kept is None, flush=True)
if kept is not None:
    junk = [[i] * 2 for i in range(2000)]
    print("len", len(kept), flush=True)
    for i in range(3): gc.collect()
    print("collected", flush=True)
    print("keys", list(kept)[:3], flush=True)
