# __module__ of every built-in type that is reachable from native modules, before and after collections.
import gc, sys
names = """_pickle _io _struct zlib _bz2 _lzma _ast time _socket _ssl select _csv _sre _random _hashlib _md5 _sha2 _blake2 _json
 _datetime _decimal _collections _functools itertools _thread _queue _contextvars array math posix _asyncio _elementtree pyexpat
 _curses _multiprocessing _lsprof _operator _abc _weakref unicodedata _sqlite3 mmap _ctypes binascii _codecs _string _statistics _heapq _bisect _opcode _tokenize _typing _uuid _zoneinfo types""".split()
seen = {}
for n in names:
    try: m = __import__(n)
    except Exception: continue
    for k in dir(m):
        v = getattr(m, k, None)
        if isinstance(v, type):
            try: seen[n + "." + k] = (v, str(v.__module__) + "", str(v.__qualname__) + "")
            except Exception: pass
for i in range(4): gc.collect()
fill = ["filler-%d" % i for i in range(50000)]
for k, (v, mod, q) in sorted(seen.items()):
    for what, old in (("__module__", mod), ("__qualname__", q)):
        try: new = getattr(v, what); ok = new == old
        except Exception as e: ok = False; new = type(e).__name__
        if not ok: print(k, what, repr(old), "->", repr(new)[:60])
print("checked", len(seen))
