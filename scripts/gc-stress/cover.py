import gc, sys

def churn():
    junk = [[i] for i in range(3000)]
    gc.collect()
    junk = {i: str(i) for i in range(500)}
    gc.collect()

def c_re_match():
    import re
    m = re.match(r"(\w+)-(\d+)", "abc-123 tail")
    churn()
    return (m.group(1), m.group(2), m.span(), m.groups())

def c_re_pattern():
    import re
    p = re.compile(r"(?P<a>\d+)\s*(?P<b>[a-z]+)")
    churn()
    return (p.findall("1 a 22 bb 333 ccc"), p.pattern, p.sub(lambda m: m.group("b").upper(), "1 a 2 b"))

def c_re_iter():
    import re
    it = re.finditer(r"\d+", "a1b22c333")
    churn()
    return [m.group() for m in it]

def c_re_split_sub():
    import re
    churn()
    return (re.split(r"[,;]\s*", "a, b;c,d"), re.sub(r"(\d)", r"<\1>", "a1b2"))

def c_csv():
    import csv, io
    buf = io.StringIO()
    w = csv.writer(buf)
    churn()
    w.writerow(["a", "b c", 'd"e'])
    w.writerow([1, 2.5, None])
    r = csv.reader(io.StringIO(buf.getvalue()))
    churn()
    return list(r)

def c_csv_dict():
    import csv, io
    r = csv.DictReader(io.StringIO("x,y\n1,2\n3,4\n"))
    churn()
    return [dict(row) for row in r]

def c_tee():
    import itertools
    a, b = itertools.tee(iter(range(10)))
    churn()
    return (list(a), list(b))

def c_itertools():
    import itertools
    g = itertools.groupby("aabbbc")
    p = itertools.product("ab", repeat=2)
    ch = itertools.chain([1, 2], (3, 4))
    s = itertools.islice(itertools.count(5), 4)
    z = itertools.zip_longest("ab", "xyz", fillvalue="-")
    acc = itertools.accumulate([1, 2, 3, 4])
    churn()
    return ([(k, len(list(v))) for k, v in g], list(p), list(ch), list(s), list(z), list(acc))

def c_functools():
    import functools
    part = functools.partial(lambda a, b, c: (a, b, c), 1, c=3)
    key = functools.cmp_to_key(lambda x, y: (x > y) - (x < y))
    @functools.lru_cache(maxsize=None)
    def sq(n):
        return [n * n]
    churn()
    return (part(2), sorted([3, 1, 2], key=key), sq(4), sq(4), functools.reduce(lambda a, b: a + b, range(5)))

def c_collections():
    import collections
    dq = collections.deque([1, 2, 3], maxlen=5)
    od = collections.OrderedDict([("a", [1]), ("b", [2])])
    P = collections.namedtuple("P", "x y")
    cm = collections.ChainMap({"a": [1]}, {"b": [2]})
    cnt = collections.Counter("abracadabra")
    dd = collections.defaultdict(list)
    dd["k"].append([1])
    churn()
    dq.append(4)
    return (list(dq), list(od.items()), P(1, [2]), dict(cm), cnt.most_common(2), dict(dd))

def c_operator():
    import operator
    ig = operator.itemgetter(1, 0)
    ag = operator.attrgetter("real")
    mc = operator.methodcaller("upper")
    churn()
    return (ig("ab"), ag(3), mc("x"))

def c_super_property():
    class A:
        def f(self):
            return ["A"]
        @property
        def p(self):
            return [self._v]
        @p.setter
        def p(self, v):
            self._v = v
    class B(A):
        def f(self):
            return super().f() + ["B"]
    b = B()
    s = super(B, b)
    churn()
    b.p = [9]
    return (b.f(), s.f(), b.p)

def c_weakref():
    import weakref
    class O:
        pass
    o = O()
    r = weakref.ref(o)
    d = weakref.WeakValueDictionary()
    d["k"] = o
    churn()
    return (r() is o, d["k"] is o)

def c_io_struct_json():
    import io, struct, json
    b = io.BytesIO(b"abc")
    sio = io.StringIO("line1\nline2\n")
    st = struct.Struct("<I2s")
    churn()
    return (b.read(), sio.readlines(), st.unpack(st.pack(7, b"ab")), json.loads(json.dumps({"a": [1, 2, {"b": None}]})))

def c_heapq_bisect():
    import heapq, bisect
    h = [5, 3, 8, 1]
    heapq.heapify(h)
    churn()
    out = [heapq.heappop(h) for _ in range(len(h))]
    return (out, bisect.bisect([1, 3, 5], 4))

def c_builtins_iters():
    e = enumerate("abc")
    z = zip("ab", [[1], [2]])
    m = map(lambda x: [x], range(3))
    f = filter(None, [0, 1, 2])
    r = reversed([1, 2, 3])
    churn()
    return (list(e), list(z), list(m), list(f), list(r), sorted("cba", key=lambda c: [c]))

def c_generators():
    def gen(n):
        for i in range(n):
            yield [i]
    g = gen(4)
    next(g)
    churn()
    return list(g)

def c_contextlib():
    import contextlib
    @contextlib.contextmanager
    def cm():
        yield [1]
    with cm() as v:
        churn()
        return v

def c_string_methods():
    s = "a,b,c"
    f = s.split
    churn()
    return (f(","), "x".join(["1", "2"]), "abc".upper, )[:2]

def c_str_format():
    t = "{} {name}"
    churn()
    return t.format([1], name=[2])

def c_dict_views():
    d = {"a": [1], "b": [2]}
    k, v, i = d.keys(), d.values(), d.items()
    churn()
    return (list(k), list(v), list(i))

def c_set_frozen():
    s = {1, 2, 3}
    fs = frozenset([4, 5])
    churn()
    return (sorted(s | fs), sorted(s & {2, 3}))

def c_exceptions():
    try:
        try:
            raise ValueError([1])
        except ValueError as e:
            churn()
            raise KeyError("k") from e
    except KeyError as k:
        return (k.args, k.__cause__.args)

def c_class_attrs():
    class K:
        x = [1]
        @staticmethod
        def s():
            return [2]
        @classmethod
        def c(cls):
            return [cls.x]
        def m(self):
            return [3]
    k = K()
    f = K.s
    g = K.c
    h = k.m
    churn()
    return (f(), g(), h(), K.x)

def c_temp_bound_method():
    out = []
    def w(n):
        churn()
        return [n]
    for k in range(3):
        out.append(w(k))
    return out

def c_deque_entries():
    from collections import deque
    d = deque()
    for i in range(40):
        d.append([i, str(i)])
    churn()
    d.appendleft(["front"])
    churn()
    return (len(d), d[0], d[-1], [e[0] for e in list(d)[1:5]])

def c_deque_iterators():
    from collections import deque
    def fwd():
        q = deque([[1], [2], [3]])
        it = iter(q)
        del q
        churn()
        return [x[0] for x in it]
    def back():
        q = deque([[1], [2], [3]])
        it = reversed(q)
        del q
        churn()
        return [x[0] for x in it]
    return (fwd(), back())

def c_deque_maxlen_dropped():
    from collections import deque
    d = deque(maxlen=3)
    for i in range(10):
        d.append([i])
        if i % 3 == 0:
            churn()
    return list(d)

def c_iterator_sources():
    import itertools
    def only(make):
        it = make()
        churn()
        return list(it)
    return (
        only(lambda: map(lambda x: [x[0] + 1], [[i] for i in range(4)])),
        only(lambda: filter(lambda x: x[0] % 2 == 0, [[i] for i in range(6)])),
        only(lambda: zip([[i] for i in range(3)], [[i] for i in range(3)])),
        only(lambda: enumerate([[i] for i in range(3)])),
        only(lambda: reversed([[i] for i in range(3)])),
        only(lambda: itertools.chain([[0]], [[1]])),
        only(lambda: itertools.islice([[i] for i in range(9)], 2, 5)),
        only(lambda: itertools.product([[0], [1]], [[2]])),
        only(lambda: itertools.combinations([[i] for i in range(3)], 2)),
        only(lambda: iter("abc" * 4)),
    )

def c_tee_clone_collected():
    import itertools
    a, b = itertools.tee([[i] for i in range(30)])
    del b
    churn()
    first = list(a)
    c, d = itertools.tee(iter([[i] for i in range(10)]))
    churn()
    return (len(first), first[-1], list(c) == list(d))

def c_cmp_to_key_keys():
    import functools
    data = [[i] for i in range(60)]
    data.reverse()
    data.sort(key=functools.cmp_to_key(lambda x, y: x[0] - y[0]))
    churn()
    return [x[0] for x in data[:5]]

def dyn(prefix, n):
    # Built at run time, so the result is a heap string no constant pool holds.
    return prefix + "".join(chr(97 + (i % 26)) for i in range(n))

def c_sre_match_dynamic():
    import re
    pat = "(" + dyn("", 3) + ")-(\\d+)"
    text = dyn("", 3) + "-" + str(12345) + dyn(" tail ", 4)
    m = re.match(pat, text)
    del pat
    churn()
    return (m.group(0), m.group(2), m.string, m.re.pattern, m.span())

def c_sre_pattern_dynamic():
    import re
    p = re.compile(dyn("(?P<w>", 2) + ")" + "|(?P<d>\\d+)")
    churn()
    return (p.pattern, sorted(p.groupindex), [m.group() for m in p.finditer(dyn("", 3) + "12")])

def c_sre_iter_dynamic():
    import re
    it = re.finditer("\\d+", dyn("a", 3) + "1b22c333")
    churn()
    return [m.group() for m in it]

def c_csv_reader_dynamic():
    import csv
    lines = [",".join([dyn("x", i % 3), str(i)]) for i in range(5)]
    r = csv.reader(iter(lines))
    del lines
    churn()
    return list(r)

def c_csv_writer_dynamic():
    import csv, io
    buf = io.StringIO(dyn("", 2))
    w = csv.writer(buf)
    del buf
    churn()
    w.writerow([dyn("a", 2), 1])
    return w.writerow([1])

def c_super_dynamic():
    class A:
        def f(self):
            return [1]
    class B(A):
        def f(self):
            return [2]
    def make():
        obj = B()
        obj.tag = [dyn("t", 4)]
        return super(B, obj)
    s = make()
    churn()
    return (s.f(), type(s).__name__)

def c_unread_local_with_weakref():
    import weakref
    class O:
        def __init__(self):
            self.v = [dyn("v", 4)]
    def unread():
        o = O()
        p = weakref.proxy(o)
        r = weakref.ref(o)
        churn()
        return (p.v, r() is not None)
    def many():
        objs = [O() for _ in range(4)]
        refs = [weakref.ref(o) for o in objs]
        churn()
        return [x().v for x in refs]
    return (unread(), many())

def c_cached_functions():
    results = []
    for _ in range(6):
        churn()
        results.append(int.from_bytes(bytes([1, 2])))
        results.append(bool.from_bytes(b"\x01"))
    return results

class Hook:
    # Collects from every hook a literal or pattern can call while it is built.
    __match_args__ = ("first", "second", "third")
    def __init__(self, name): self.name = name
    def __hash__(self): churn(); return hash(self.name)
    def __eq__(self, other): churn(); return isinstance(other, Hook) and self.name == other.name
    def __format__(self, spec): churn(); return self.name + spec
    def __repr__(self): churn(); return "<" + self.name + ">"
    first = property(lambda self: (churn(), "1" + self.name)[1])
    second = property(lambda self: (churn(), "2" + self.name)[1])
    third = property(lambda self: (churn(), "3" + self.name)[1])

def dup(text): return text + "-" + text

def c_fstring_hooks():
    return f"{dup('a')}|{Hook('h')}|{dup('b')}|{Hook('i'):{dup('s')}}|{dup('c')}|{Hook('j')!r}|{dup('d')}"

def c_dict_set_literal_hooks():
    d = {Hook("a"): dup("1"), dup("k"): dup("2"), Hook("b"): [dup("3")]}
    s = {Hook("a"), dup("k"), Hook("b"), dup("l")}
    return ([str(getattr(k, "name", k)) for k in d], list(d.values()), sorted(getattr(k, "name", k) for k in s))

def c_match_class_hooks():
    match Hook(dup("x")):
        case Hook(a, b, third=c):
            return (a, b, c)

def c_class_keywords():
    class Meta(type):
        def __new__(m, n, b, ns, **k): churn(); return super().__new__(m, n, b, ns)
        def __init__(c, n, b, ns, **k): churn(); c.keywords = k
    class A(metaclass=Meta, p=dup("p"), q=dup("q")):
        value = dup("v")
    return (sorted(A.keywords.items()), A.value)

def c_floats():
    def f(a=1.5 * 3, *, b=complex(2, 3) * 2): return (a, b)
    x = 7 * 0.25
    def g(): return x
    class R:
        def __radd__(self, other): churn(); return other * 2
    held = {i * 0.5: complex(i, i) for i in range(4)}
    churn()
    keyed = sorted([3, 1, 2], key=lambda v: (churn(), v * -1.5)[1])
    return (f(), g(), held, keyed, (3 * 0.5) + R(), [0.5 * 3, len(str(churn())), 0.5 * 5])

def twice(text): return (text + "-" + text).encode()

def wide(k): return (1 << 70) + k

def c_bytes_ints_join():
    def g():
        for i in range(4): churn(); yield twice(str(i))
    r=(b"|".join(g()), twice("s").join([twice("a"),twice("b")]), bytearray(b",").join(g()))
    return r

def c_bytes_ints_it():
    it=iter(twice("abc")); churn(); a=[next(it)]; churn(); a+=list(it)
    bt=iter(bytearray(twice("xy"))); churn(); b=[]
    for v in bt: churn(); b.append(v)
    r=(a,b,[x for x in twice("q") if churn() is None])
    return r

def c_bytes_ints_mv():
    m=memoryview(twice("hello")); churn(); churn()
    s=m[1:4]; del m; churn(); churn()
    c=memoryview(twice("abcdefg")+b"8"*1).cast("H"); churn(); churn()
    r=(bytes(s),s.tolist(),len(c),bytes(c)); s.release()
    w=memoryview(bytearray(twice("zz"))); churn(); w[0]=65; churn(); r+=(bytes(w),)
    return r

def c_bytes_ints_sub():
    class X(bytes): pass
    class Y(int): pass
    x=X(twice("sub")); y=Y(wide(3)); churn(); churn()
    r=(bytes(x),x+twice("t"),y+1,int(y),{x:1}[twice("sub")],hash(y)==hash(wide(3)))
    return r

def c_bytes_ints_keys():
    d={twice(str(i)):wide(i) for i in range(6)}; churn(); churn()
    s={wide(i) for i in range(5)}; churn(); churn()
    r=(sorted(d.items()),sorted(s),d[twice("3")],wide(2) in s,frozenset([twice("u")])=={twice("u")})
    return r

def c_bytes_ints_bigops():
    class R:
        def __radd__(s,o): churn(); return o
        def __index__(s): churn(); return wide(9)
    r=((wide(1)+R())+(wide(2)+R()), divmod(wide(5)**3,wide(7)), pow(wide(3),5,wide(1)+2), sum((churn(),wide(i))[1] for i in range(4)), max([wide(i) for i in range(5)],key=lambda v:(churn(),-v)[1]), sorted([wide(i%3) for i in range(5)],key=lambda v:(churn(),v)[1]), int(R()), -wide(4), ~wide(4), abs(-wide(4)), wide(1)<<9, wide(1)>>3, wide(5)//3, wide(5)%7, wide(2)/wide(1)>0, str(wide(1)), hex(wide(1)), f"{wide(1)}", [wide(1)]*2)
    return r

def c_bytes_ints_struct():
    import struct
    r=[]
    for t in struct.iter_unpack("<Q",b"\xff"*8+twice("abcdefgh")[:8]): churn(); r.append(t)
    p=struct.pack("<QQ",2**64-1,2**64-2); churn(); churn(); u=struct.unpack("<QQ",p); churn(); churn(); r+=[p,u]
    s=struct.Struct("3s"); q=s.unpack(twice("k")); churn(); churn(); r.append(q)
    return r

def c_bytes_ints_code():
    def f(a=twice("d"),*,b=wide(1)): return a,b,b"const",1180591620717411303425
    churn(); churn(); x=f(); churn(); churn()
    class K:
        v=twice("cls"); n=wide(4)
        def __init__(s): s.b=twice("inst")
    k=K(); churn(); churn()
    def gen():
        y=twice("g"); z=wide(6); churn(); yield y; churn(); yield z
    def clo():
        y=twice("c"); z=wide(7)
        return lambda:(y,z)
    c=clo(); churn(); churn(); r=(x,K.v,K.n,k.b,list(gen()),c())
    return r

def c_bytes_ints_meth():
    class S:
        def __bytes__(s): churn(); return twice("dunder")
    class I:
        def __index__(s): churn(); return 65
    b=twice("abc"); r=(bytes(S()),bytes([I(),66]),b.split(b"-"),b.partition(b"-"),b.replace(twice("a")[:1],twice("r")),b"%s|%b|%d"%(twice("m"),S(),wide(1)),b[1:3],b*2,b+b,b.decode(),str(b,"ascii"),b.translate(bytes(range(256))),b.hex(),int.from_bytes(b*3,"big"),wide(3).to_bytes(12,"big"),twice("e").center(11),b"".join(map(bytes,[S(),S()])))
    return r

def c_ranges():
    it = iter(range(2, 40, 7))
    big = iter(range(2**70, 2**70 + 3))
    kept = [range(i, i + 3) for i in range(5)]
    first = (next(it), next(big) - 2**70)
    churn()
    total = 0
    for i in range(3):
        for j in range(2**65, 2**65 + 2):
            churn()
            total += i + j - 2**65
    part = range(100)[10:20:3]
    churn()
    rev = reversed(range(4))
    churn()
    return (first, list(it), [b - 2**70 for b in big], [list(r) for r in kept], total, list(part), part, list(rev))

CASES = [n for n in dir() if n.startswith("c_")]
if len(sys.argv) > 1:
    CASES = [c for c in CASES if c == sys.argv[1]]
for name in sorted(CASES):
    print(name, repr(globals()[name]()))
