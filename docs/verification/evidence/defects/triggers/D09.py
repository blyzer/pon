# Marshal data that ends inside a dict.
import marshal, io
for data in (b"{", marshal.dumps({1: 2})[:-1]):
    try: print(marshal.loads(data))
    except Exception as e: print(type(e).__name__)
print(marshal.load(io.BytesIO(marshal.dumps({1: 2}))))
