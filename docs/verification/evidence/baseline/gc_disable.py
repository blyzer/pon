import gc, weakref
gc.disable()
class N: pass
def make():
    n = N(); n.me = n
    return weakref.ref(n)
r = make()
x = []
for i in range(3000000):
    x = [i, x and None, "a" * 40]
print("after gc.disable, cyclic object still alive:", r() is not None)
print(gc.get_count(), gc.get_stats()[0], gc.collect())
