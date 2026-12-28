class M:
    def __init__(self, name, fail): self.name = name; self.fail = fail
    def __enter__(self):
        if self.fail: raise RuntimeError(self.name)
    def __exit__(self, *a): print("exit", self.name)
try:
    with M("a", False), M("b", True): pass
except RuntimeError: print("caught")
try:
    with M("c", False):
        with M("d", True): pass
except RuntimeError: print("caught")
def f():
    with M("e", False), M("g", True): pass
try: f()
except RuntimeError: print("caught")
try:
    with M("h", False):
        raise RuntimeError
except RuntimeError: print("caught")
