# No weakref, no __del__, no thread, no C extension.
# `old` survives one collection; a new container is then its only holder.
# When both die, the collector finalizes `old` (frees its table) but keeps the
# new container, which is too young. The next collection traces the container
# and follows it into the freed table.
import gc, sys
kind, holder, N = sys.argv[1], sys.argv[2], int(sys.argv[3])
class C: pass
def make():
    old = set(range(N)) if kind == "set" else dict.fromkeys(range(N)) if kind == "dict" else frozenset(range(N))
    gc.collect()
    if holder == "list": return [old]
    if holder == "tuple": return (old,)
    if holder == "dict": return {1: old}
    if holder == "set": return {old}
    c = C(); c.x = old; return c
def drop():
    make()
for i in range(3):
    drop(); gc.collect(); gc.collect()
print("ok")
