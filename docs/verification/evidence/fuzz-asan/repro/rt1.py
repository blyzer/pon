import marshal
data = b"\xbe\x02\0\0\0:\xce\xce\xce\xce\xce"[:]
v = marshal.loads(data); print(v)
w = marshal.dumps(v); print(w)
try: print(marshal.loads(w))
except Exception as e: print(type(e).__name__, e)
