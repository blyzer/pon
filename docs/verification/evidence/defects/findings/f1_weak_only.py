# F1: the object is reachable ONLY through the weak reference. If the owner also
# held it strongly, the collector would protect it and nothing would show.
import gc, weakref
class D(dict): pass
class Node: pass
class Owner:
    def __init__(self, ref): self.ref = ref; self.me = self
    def __del__(self): saved.append(self.ref())
saved = []
def make(n):
    for i in range(n):
        d = D(); d["key" + str(i)] = [i, i]; d["me"] = d
        x = Node(); x.value = i; x.me = x
        Owner(weakref.ref(d)); Owner(weakref.ref(x))
make(50)
for _ in range(4): gc.collect()
got = [o for o in saved if o is not None]
print("fetched", len(got), "of", len(saved), flush=True)
nodes = [o for o in got if type(o) is Node]
print("instances without their attributes", sum(not hasattr(o, "value") for o in nodes), "of", len(nodes), flush=True)
junk = [[i] * 2 for i in range(20000)]
bad = 0
for o in got:
    if type(o) is D:
        keys = list(o)
        bad += not (len(keys) == 2 and type(keys[0]) is str and keys[0].startswith("key") and keys[1] == "me")
print("dicts with wrong keys", bad, flush=True)
