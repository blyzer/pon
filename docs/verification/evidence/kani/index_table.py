#!/usr/bin/env python3
"""The set's index table, for EVERY table size N and element count n.

A hand-written model of set_.rs `remove_entry`, `insert_bucket_hashed` and
`position_of_entry`; it does not read the Rust code. Each lemma is a query that
must be unsatisfiable. `--broken` uses the test of planted defect D05."""
import sys, time
from z3 import *

broken = "--broken" in sys.argv
NONE, DELETED = -1, -2          # other bucket values are element indexes
N, n, r, q, new = Ints("N n removed q new")
b = Function("bucket", IntSort(), IntSort())
place = Function("place", IntSort(), IntSort())
home = Function("home", IntSort(), IntSort())
i, x = Ints("i x")

next_ = lambda at: If(at == N - 1, 0, at + 1)
prev = lambda at: If(at == 0, N - 1, at - 1)
steps = lambda a, z: If(z >= a, z - a, z - a + N)     # probe steps from a to z
inside = lambda at: And(0 <= at, at < N)

def parts(b, place, home, n, i, x):
    """The invariant for one element i and one bucket x."""
    element = Implies(And(0 <= i, i < n), And(
        inside(place(i)), inside(home(i)), b(place(i)) == i,
        Implies(And(inside(x), steps(home(i), x) < steps(home(i), place(i))), b(x) != NONE)))
    bucket = Implies(inside(x), And(DELETED <= b(x), b(x) < n,
        Implies(b(x) >= 0, place(b(x)) == x)))
    return And(element, bucket)

# With the broken test Z3 does not decide the general question, so ask about a small table.
valid = [*([N == 8, n == 2] if broken else [N > 0]), n >= 0, ForAll([i, x], parts(b, place, home, n, i, x), patterns=[MultiPattern(place(i), b(x))])]

def lemma(name, *hypotheses, goal):
    s = Solver(); s.set("timeout", 60000)
    s.add(*hypotheses, Not(goal))
    t = time.time(); result = s.check()
    print(f"{name}: {'proved' if result == unsat else 'FAILS' if result == sat else 'unknown'} ({(time.time() - t) * 1000:.0f} ms)")
    if result == sat:
        m = s.model(); size = m[N].as_long(); count = m[n].as_long()
        shown = {-1: "-", -2: "x"}
        value = lambda e: m.eval(e, model_completion=True).as_long()
        print("   N =", size, "buckets", [shown.get(value(b(k)), value(b(k))) for k in range(min(size, 12))],
              "homes", [value(home(k)) for k in range(min(count, 12))], "cleared bucket", value(q))
    return result == unsat

I, X = Ints("I X")              # arbitrary, so the goals hold for all
ok = True
s = Solver(); s.add(*valid, N == 8, n == 2); print("a valid table exists:", s.check())

# 1. The pass over all buckets: the removed index becomes a marker, higher ones move down.
b1 = lambda at: If(b(at) == r, DELETED, If(b(at) > r, b(at) - 1, b(at)))
moved = lambda f: (lambda k: f(If(k >= r, k + 1, k)))
ok &= lemma("remove, marking pass", *valid, 0 <= r, r < n,
            goal=parts(b1, moved(place), moved(home), n - 1, I, X))

# 2. One step of the clean-up loop. Its test is made once; `next is empty` then carries over.
empty_neighbour = b(prev(q)) == NONE if broken else b(next_(q)) == NONE
b2 = lambda at: If(at == q, NONE, b(at))
ok &= lemma("remove, one clean-up step", *valid, inside(q), b(q) == DELETED, empty_neighbour,
            goal=And(parts(b2, place, home, n, I, X)))
if not broken:
    ok &= lemma("remove, the test carries over to the previous bucket", N > 1, inside(q),
                goal=And(inside(prev(q)), b2(next_(prev(q))) == NONE))

# 3. Insertion into the first free bucket after the home of the new element.
b3 = lambda at: If(at == q, n, b(at))
place3 = lambda k: If(k == n, q, place(k))
home3 = lambda k: If(k == n, new, home(k))
ok &= lemma("insert into the first free bucket", *valid, inside(q), inside(new), b(q) < 0,
            ForAll([x], Implies(And(inside(x), steps(new, x) < steps(new, q)), b(x) >= 0), patterns=[b(x)]),
            goal=parts(b3, place3, home3, n + 1, I, X))

# 4. A probe that is not yet at element I goes on, gets one step nearer, and never meets an empty bucket.
ok &= lemma("lookup reaches every element", *valid, 0 <= I, I < n, inside(q),
            steps(home(I), q) <= steps(home(I), place(I)), q != place(I),
            goal=And(b(q) != NONE, b(q) != I, steps(next_(q), place(I)) == steps(q, place(I)) - 1,
                     steps(home(I), next_(q)) <= steps(home(I), place(I))))
sys.exit(not ok)
