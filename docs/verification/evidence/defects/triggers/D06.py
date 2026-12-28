# __eq__ changes the dict while a lookup is running.
class K:
    def __init__(self, name): self.name = name; self.hook = None
    def __hash__(self): return 7
    def __eq__(self, other):
        hook, self.hook = self.hook, None
        if hook: hook()
        return isinstance(other, K) and self.name == other.name
def run(change):
    a, b = K("a"), K("b")
    d = {1: "one", 2: "two", a: "A", b: "B"}
    a.hook = lambda: change(d)
    try: return d.get(K("a"))
    except Exception as e: return type(e).__name__ + ": " + str(e)
print(run(lambda d: d.pop(1)))
print(run(lambda d: (d.pop(1), d.pop(2))))
print(run(lambda d: d.clear()))
