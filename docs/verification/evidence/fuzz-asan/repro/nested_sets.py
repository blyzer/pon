# Equal nested sets, built in another order, should be written alike:
# CPython sorts the members of a set for this, so that .pyc files are reproducible.
import marshal
def f(*x): return frozenset(x)
a = marshal.dumps({f(1, 2), f(1, 3)})
b = marshal.dumps({f(2, 1), f(1, 3)})
one = marshal.dumps({f(1, 2)}), marshal.dumps({f(2, 1)})
order = lambda d: [v for t, v in zip(d, d[1:]) if t & 127 == ord("i") or t & 127 == ord("r")]
print("nested:", order(a), order(b), order(a) == order(b)); print("single:", one[0] == one[1])
