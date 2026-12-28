# len() must bind __len__ through the descriptor protocol (what MagicMock uses).
class Proxy:
    def __get__(self, obj, cls=None): return lambda: 7
class C: pass
C.__len__ = Proxy()
print(len(C()))
class Call:
    def __call__(self): return 5
class E: __len__ = Call()
print(len(E()))
from unittest.mock import MagicMock
m = MagicMock(); m.__len__.return_value = 7
print(type(m).__dict__.get("__len__") is not None, m.__len__(), len(m))
