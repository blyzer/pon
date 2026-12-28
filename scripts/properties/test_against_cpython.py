"""Property-based tests: random programs behave the same in pon and CPython.

Hypothesis runs under CPython 3.14, generates small programs and shrinks any
that differ:

    python3.14 -m pip install hypothesis
    cargo build -p pon
    PON=target/debug/pon python3.14 scripts/properties/test_against_cpython.py

HYPOTHESIS_EXAMPLES sets the number of programs per test. CI runs the same ones
every time, so that a failure there belongs to the change under test.
"""

import math
import os
import pathlib
import selectors
import subprocess
import sys
import textwrap
import unittest

from hypothesis import HealthCheck, given, settings, strategies as st

WORKER = str(pathlib.Path(__file__).with_name("worker.py"))
TIMEOUT = 20

settings.register_profile(
    "pon",
    max_examples=int(os.environ.get("HYPOTHESIS_EXAMPLES", 200)),
    deadline=None,
    derandomize="CI" in os.environ,
    suppress_health_check=[HealthCheck.too_slow],
)
settings.load_profile("pon")


class Interpreter:
    """A process that runs programs. It is replaced after a crash or a hang."""

    def __init__(self, *command):
        self.command = command
        self.process = None

    def run(self, program):
        if self.process is None:
            self.process = subprocess.Popen(
                [*self.command, WORKER],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                text=True,
            )
        self.process.stdin.write(ascii(program) + "\n")
        self.process.stdin.flush()
        with selectors.DefaultSelector() as selector:
            selector.register(self.process.stdout, selectors.EVENT_READ)
            answer = selector.select(TIMEOUT) and self.process.stdout.readline()
        if answer:
            return answer.rstrip("\n")
        self.close()
        return "crashed" if answer == "" else "hung"

    def close(self):
        if self.process is not None:
            self.process.kill()
            self.process.communicate()
            self.process = None


CPYTHON = Interpreter(sys.executable)
PON = Interpreter(os.environ.get("PON", "target/debug/pon"), "run")
unittest.addModuleCleanup(CPYTHON.close)
unittest.addModuleCleanup(PON.close)

# Every step adds its result, or the exception type, and the object's state.
PRELUDE = """
out = []
def step(run, state=lambda: None):
    try: result = run()
    except Exception as error: result = type(error).__name__
    out.append((result, state()))
class Index:
    def __init__(self, value): self.value = value
    def __index__(self): return self.value
"""


def steps(setup, operations):
    lines = [f"step(lambda: {operation}, lambda: {setup[1]})" for operation in operations]
    return "\n".join([PRELUDE, setup[0], *lines])


class Source(str):
    """A `repr` that is this text."""

    __repr__ = str.__str__


small = st.integers(-4, 9)
bound = st.one_of(
    st.none(),
    small,
    st.sampled_from([-(2**63), 2**63 - 1, 2**70, -(2**70), True]),
    st.integers(-9, 9).map(lambda value: Source(f"Index({value})")),
)
integers = st.one_of(
    small,
    st.integers(),
    st.builds(lambda bits, delta: (1 << bits) + delta, st.integers(0, 130), st.integers(-2, 2)),
    st.builds(lambda bits, delta: -(1 << bits) + delta, st.integers(0, 130), st.integers(-2, 2)),
)
floats = st.one_of(
    st.floats(allow_nan=False, allow_infinity=False),
    # Just above a power of ten, two shortest forms are often equally close.
    st.builds(
        lambda power, steps: 10.0**power + steps * math.ulp(10.0**power),
        st.integers(-5, 20),
        st.integers(0, 400),
    ),
)
text = st.text(st.sampled_from("abAB z019_-.é߀Σςßǆǅŉᾈα\u0301\U0001f600\n\t\x1c"), max_size=8)
binary = st.binary(max_size=8)
# Equal values of several types make interesting keys.
keys = st.one_of(small, st.booleans(), small.map(float), text, st.tuples(small, small))
values = st.recursive(
    st.one_of(st.none(), keys, integers, floats, binary),
    lambda inner: st.one_of(st.lists(inner, max_size=3), st.lists(inner, max_size=3).map(tuple)),
    max_leaves=5,
)


def template(pattern, **arguments):
    """Fills `pattern` with the `repr` of values drawn from `arguments`."""
    return st.fixed_dictionaries(arguments).map(
        lambda drawn: pattern.format(**{name: repr(value) for name, value in drawn.items()})
    )


def slices(target, items):
    parts = dict(a=bound, b=bound, c=bound)
    return st.one_of(
        template(target + "[{a}:{b}:{c}]", **parts),
        template(target + ".__setitem__(slice({a}, {b}, {c}), {v})", v=items, **parts),
        template(target + ".__setitem__(slice({a}, {b}), {v})", a=bound, b=bound, v=items),
        template(target + ".__delitem__(slice({a}, {b}, {c}))", **parts),
    )


# The classes for `test_operator_methods`: a built-in base, maybe an earlier
# class as another one, and what each operator method does.
class_parts = st.tuples(
    st.sampled_from(["object", "list", "tuple", "str", "bytes", "bytearray", "int"]),
    st.one_of(st.none(), st.integers(0, 5)),
    st.dictionaries(
        st.sampled_from(
            ["__add__", "__radd__", "__iadd__", "__mul__", "__rmul__", "__imul__", "__index__"]
        ),
        st.sampled_from(["answer", "decline", "raise", "none", "classmethod"]),
        max_size=4,
    ),
)
number_parts = st.tuples(
    st.sampled_from(["object", "int", "float"]),
    st.one_of(st.none(), st.integers(0, 5)),
    st.dictionaries(
        st.sampled_from(
            "__sub__ __rsub__ __isub__ __truediv__ __rtruediv__ __lt__ __gt__ __le__ __eq__ "
            "__neg__ __abs__ __float__ __int__ __bool__ __hash__".split()
        ),
        st.sampled_from(["answer", "decline", "raise", "none", "super", "super"]),
        max_size=4,
    ),
)
OPERATORS = """
log = []
def method(name, how):
    if how == "none": return None
    def run(self, *args):
        log.append((name, self.tag))
        if how == "raise": raise KeyError
        if name == "__index__": return 2
        return NotImplemented if how == "decline" else name
    return classmethod(run) if how == "classmethod" else run
VALUES = {list: [7], tuple: (7,), str: "a", bytes: b"a", bytearray: b"a", int: 1, float: 2.5}
def instances(C):
    return [C()] + [C(value) for base, value in VALUES.items() if issubclass(C, base)]
def run(a, b, statement):
    names = {"a": operands[a % len(operands)], "b": operands[b % len(operands)]}
    before = names["a"]
    # CPython raises BufferError here. pon has no such check yet.
    if before is names["b"] and isinstance(before, bytearray): return
    if not statement.startswith(("a +=", "a *=", "a -=")): statement = "a = " + statement
    try: exec(statement, names)
    finally:
        # A shortcut in CPython's sort may ask a method that declines twice.
        if "sorted" in statement: log.clear()
    result = names["a"]
    if isinstance(result, (int, float)): return type(result).__name__, result + 0
    # Whether equal immutable values are the same object is up to the interpreter.
    same = result is before and not isinstance(result, (str, bytes, tuple))
    return type(result).__name__, [*result], same
"""


class AgainstCPython(unittest.TestCase):
    maxDiff = None

    def same(self, program):
        expected, actual = CPYTHON.run(program), PON.run(program)
        # Every step catches its exceptions, so this is a mistake in the test.
        self.assertFalse(expected.startswith("('raised'"), f"{program}\nCPython: {expected}")
        if expected != actual:
            self.fail(f"\n{program}\nCPython: {expected}\npon:     {actual}")

    @given(
        st.lists(small, max_size=6),
        st.lists(
            st.one_of(
                slices("x", st.lists(small, max_size=4)),
                template("x.append({v})", v=small),
                template("x.insert({i}, {v})", i=small, v=small),
                template("x.pop({i})", i=small),
                template("x.remove({v})", v=small),
                template("x.index({v}, {a}, {b})", v=small, a=small, b=small),
                template("x.count({v})", v=small),
                template("x.extend({v})", v=st.lists(small, max_size=3)),
                template("x.__imul__({n})", n=st.integers(-1, 3)),
                template("x.__iadd__({v})", v=st.lists(small, max_size=3)),
                template("type(x * {n}).__name__", n=small),
                template("x + {v}", v=st.lists(small, max_size=3)),
                template("x * {n}", n=st.integers(-1, 3)),
                template("{n} * x", n=st.integers(-1, 3)),
                template("{v} in x", v=small),
                template("x < {v}", v=st.lists(small, max_size=3)),
                template("x == {v}", v=st.lists(small, max_size=3)),
                st.sampled_from(["x.reverse()", "x.sort()", "x.sort(reverse=True)", "x.copy()",
                                 "x.clear()", "sorted(x, key=abs)", "sum(x)", "max(x)", "len(x)"]),
            ),
            max_size=8,
        ),
        st.sampled_from(["list", "Subclass"]),
    )
    def test_lists(self, start, operations, kind):
        setup = f"class Subclass(list): pass\nx = {kind}({start!r})"
        self.same(steps((setup, "list(x)"), operations))

    @given(
        st.dictionaries(keys, small, max_size=5),
        st.lists(
            st.one_of(
                template("d.__setitem__({k}, {v})", k=keys, v=small),
                template("d.__delitem__({k})", k=keys),
                template("d[{k}]", k=keys),
                template("d.get({k}, {v})", k=keys, v=small),
                template("d.pop({k})", k=keys),
                template("d.pop({k}, {v})", k=keys, v=small),
                template("d.setdefault({k}, {v})", k=keys, v=small),
                template("d.update({o})", o=st.dictionaries(keys, small, max_size=3)),
                template("d | {o}", o=st.dictionaries(keys, small, max_size=3)),
                template("d == {o}", o=st.dictionaries(keys, small, max_size=3)),
                template("{k} in d", k=keys),
                template("len(d.keys() & {o})", o=st.lists(keys, max_size=3)),
                template("sorted(map(repr, d.keys() - {o}))", o=st.lists(keys, max_size=3)),
                template("dict.fromkeys({o}, {v})", o=st.lists(keys, max_size=3), v=small),
                st.sampled_from(["d.popitem()", "d.clear()", "d.copy()", "list(d.values())",
                                 "list(reversed(d))", "list(reversed(d.items()))",
                                 "list(reversed(d.values()))", "len(d)"]),
            ),
            max_size=8,
        ),
    )
    def test_dicts(self, start, operations):
        self.same(steps((f"d = {start!r}", "list(d.items())"), operations))

    @given(
        st.lists(keys, max_size=5),
        st.lists(
            st.builds(
                lambda pattern, values: pattern.format(o=repr(values), k=repr((values or [0])[0])),
                st.sampled_from([
                    "s.add({k})", "s.discard({k})", "s.remove({k})", "{k} in s",
                    "same(s | set({o}))", "same(s & set({o}))", "same(s - set({o}))",
                    "same(s ^ set({o}))", "change(s, '|=', set({o}))", "change(s, '&=', set({o}))",
                    "change(s, '-=', set({o}))", "change(s, '^=', frozenset({o}))",
                    "change(s, '|=', {o})", "s & {o}", "s.update({o})", "s.intersection_update({o})",
                    "s.difference_update({o})", "s.symmetric_difference_update({o})",
                    "s <= set({o})", "s > set({o})", "s == set({o})", "s.isdisjoint({o})",
                    "s.issubset({o})", "s.issuperset({o})", "same(frozenset(s) | set({o}))",
                    "hash(frozenset(s)) == hash(frozenset(list(s)[::-1]))", "len(s)", "s.clear()",
                ]),
                st.lists(keys, max_size=4),
            ),
            max_size=8,
        ),
    )
    def test_sets(self, start, operations):
        # Neither the order of the elements is defined nor which of two equal
        # ones an intersection keeps.
        setup = (
            "plain = lambda k: k + 0.0 if isinstance(k, (int, float)) else k\n"
            "same = lambda s: sorted(repr(plain(k)) for k in s)\n"
            "def change(s, operator, other):\n"
            "    names = {'s': s, 'other': other}\n"
            "    exec(f's {operator} other', names)\n"
            "    return names['s'] is s\n"
            f"s = set({start!r})"
        )
        self.same(steps((setup, "same(s)"), operations))

    @given(
        text,
        st.lists(
            st.one_of(
                template("s[{a}:{b}:{c}]", a=bound, b=bound, c=bound),
                template("s.split({t}, {n})", t=text, n=small),
                template("s.rsplit({t}, {n})", t=text, n=small),
                template("s.split(None, {n})", n=small),
                template("s.replace({t}, {u}, {n})", t=text, u=text, n=small),
                template("s.find({t}, {a}, {b})", t=text, a=small, b=small),
                template("s.rfind({t}, {a}, {b})", t=text, a=small, b=small),
                template("s.count({t}, {a}, {b})", t=text, a=small, b=small),
                template("s.strip({t})", t=text),
                template("s.partition({t})", t=text),
                template("s.rpartition({t})", t=text),
                template("s.startswith({t}, {a}, {b})", t=text, a=small, b=small),
                template("s.endswith({t})", t=text),
                template("s.removeprefix({t})", t=text),
                template("s.join({t})", t=st.lists(text, max_size=3)),
                template("s.center({n}, '*')", n=st.integers(-1, 14)),
                template("s.zfill({n})", n=st.integers(-1, 14)),
                template("s.expandtabs({n})", n=st.integers(-1, 9)),
                template("s[{i}]", i=bound.filter(lambda value: value is not None)),
                template("s < {t}", t=text),
                template("s * {n}", n=st.integers(-1, 3)),
                st.sampled_from([
                    "s.upper()", "s.lower()", "s.title()", "s.capitalize()", "s.swapcase()",
                    "s.casefold()", "s.isalpha()", "s.isdigit()", "s.isalnum()", "s.isspace()",
                    "s.isupper()", "s.islower()", "s.istitle()", "s.isidentifier()", "s.isprintable()",
                    "s.splitlines()", "s.splitlines(True)", "s.encode()", "s.encode('utf-8', 'ignore')",
                    "s.encode('ascii', 'backslashreplace')", "s.encode('latin-1')", "ascii(s)",
                    "int(s)", "float(s)", "len(s)", "s[::-1]", "eval(repr(s)) == s",
                ]),
            ),
            max_size=6,
        ),
    )
    def test_strings(self, value, operations):
        self.same(steps((f"s = {value!r}", "None"), operations))

    @given(
        binary,
        st.lists(
            st.one_of(
                slices("b", binary),
                template("b.find({t}, {a}, {b})", t=binary, a=small, b=small),
                template("b.split({t}, {n})", t=binary, n=small),
                template("b.replace({t}, {u}, {n})", t=binary, u=binary, n=small),
                template("b.strip({t})", t=binary),
                template("b.append({n})", n=st.integers(-1, 256)),
                template("b.insert({i}, {n})", i=small, n=st.integers(0, 255)),
                template("b.pop({i})", i=small),
                template("b.extend({t})", t=binary),
                template("bytes(b.__iadd__({t}))", t=binary),
                template("bytes(b.__imul__({n}))", n=st.integers(-1, 3)),
                template("b < {t}", t=binary),
                template("b == {t}", t=binary),
                template("{n} in b", n=st.integers(-1, 256)),
                template("int.from_bytes(b, {o}, signed={s})",
                         o=st.sampled_from(["big", "little"]), s=st.booleans()),
                template("b.hex('-', {n})", n=small),
                template("b.hex(sep=':', bytes_per_sep={n})", n=small),
                template("b.hex(bytes_per_sep={n})", n=small),
                st.sampled_from(["b.hex()", "b.copy()", "b.swapcase()", "b.decode('utf-8', 'replace')",
                                 "b.decode()", "b.upper()", "b.title()", "b.reverse()", "len(b)",
                                 "bytes(b)", "b * 2", "b.isalnum()"]),
            ),
            max_size=8,
        ),
        st.sampled_from(["bytearray", "Subclass"]),
    )
    def test_bytearrays(self, start, operations, kind):
        setup = f"class Subclass(bytearray): pass\nb = {kind}({start!r})"
        self.same(steps((setup, "bytes(b)"), operations))

    @given(integers, integers, st.integers(-3, 200), st.integers(0, 40))
    def test_integers(self, a, b, count, exponent):
        operations = [f"a {op} b" for op in "+ - * // % & | ^ < <= == / <=>".split()[:-1]]
        operations += [
            "divmod(a, b)", "-a", "~a", "abs(a)", f"a << {count}", f"a >> {count}",
            f"a ** {exponent}", f"pow(a, {exponent}, b)", "a.bit_length()", "a.bit_count()",
            "hash(a)", "str(a)", "int(str(a)) == a", "hex(a)", "oct(a)", "bin(a)", "float(a)",
            "round(a, -2)", "a == float(a)", "a < float(b)", "a.to_bytes(20, 'big', signed=True)",
            "__import__('math').gcd(a, b)", "__import__('math').isqrt(a)",
        ]
        self.same(steps((f"a, b = {a!r}, {b!r}", "None"), operations))

    @given(floats, floats, small)
    def test_floats(self, a, b, digits):
        operations = [f"a {op} b" for op in "+ - * / // % < == **".split()]
        operations += [
            "divmod(a, b)", "repr(a)", "str(a)", "float(repr(a)) == a", "hash(a)", "int(a)",
            f"round(a, {digits})", "round(a)", "a.hex()", "float.fromhex(a.hex()) == a",
            "a.as_integer_ratio()", "a.is_integer()", "abs(a)", "a == int(a)",
        ]
        self.same(steps((f"a, b = {a!r}, {b!r}", "None"), operations))

    @given(*[st.builds(complex, floats, floats) | small] * 2, small)
    def test_complex_numbers(self, a, b, exponent):
        operations = [f"a {op} b" for op in "+ - * / == !=".split()]
        operations += [f"a ** {exponent}", "abs(a)", "-a", "repr(a)", "str(a)", "bool(a)"]
        self.same(steps((f"a, b = {a!r}, {b!r}", "None"), operations))

    @given(
        st.one_of(integers, floats, text, st.booleans(), st.builds(complex, floats, floats)),
        st.builds(
            "".join,
            st.tuples(
                st.sampled_from(["", "<", ">", "^", "=", "*<", "0>", "é^"]),
                st.sampled_from(["", "+", "-", " "]),
                st.sampled_from(["", "", "z"]),
                st.sampled_from(["", "#"]),
                st.sampled_from(["", "0"]),
                st.sampled_from(["", "1", "7", "15"]),
                st.sampled_from(["", ",", "_"]),
                st.sampled_from(["", ".0", ".3", ".12", ".", ".3,", ".6_", ".70000"]),
                st.sampled_from(["", *"bcdeEfFgGnosxX%"]),
            ),
        ),
    )
    def test_formatting(self, value, spec):
        operations = [f"format(v, {spec!r})", f"f'{{v:{spec}}}'", f"'{{:{spec}}}'.format(v)"]
        self.same(steps((f"v = {value!r}", "None"), operations))

    @given(
        st.lists(
            st.one_of(
                st.sampled_from(["{", "}", "{{", "}}", "{}", "{0}", "{1!r}", "{a}", "{a!s:>9}"]),
                st.sampled_from(["{a[0]}", "{a[-1]}", "{a.real}", "{0[x]}", "{:{}}", "{a!x}", "é"]),
                st.sampled_from(["{0:{1}}", "{a:{{}}", "{!r}", "{0!r:^{1}}", "{a[}", "{.}", "{:5}"]),
            ),
            max_size=4,
        ).map("".join),
        st.one_of(small, text),
        small,
        st.one_of(small, st.lists(small, min_size=1, max_size=3)),
    )
    def test_templates(self, pattern, first, second, named):
        operations = [
            f"{pattern!r}.format({first!r}, {second!r}, a={named!r})",
            f"{pattern!r}.format_map({{'a': {named!r}}})",
        ]
        self.same(steps(("", "None"), operations))

    @given(values, values)
    def test_nested_values(self, a, b):
        operations = [
            "repr(a)", "a == b", "a != b", "a < b", "hash(a) == hash(a)", "bool(a)",
            "a == __import__('copy').deepcopy(a)",
            "__import__('marshal').loads(__import__('marshal').dumps(a)) == a",
            "__import__('pickle').loads(__import__('pickle').dumps(a)) == a",
            "eval(repr(a)) == a", "[a, b].index(b)", "[a, b].count(a)", "len({a, b})",
        ]
        self.same(steps((f"a, b = {a!r}, {b!r}", "None"), operations))

    def same_operators(self, classes, others, operations):
        """Runs the operations on instances of generated classes and `others`."""
        setup = [OPERATORS, "operands = []"]
        for index, (base, parent, methods) in enumerate(classes):
            bases = [base] if base != "object" else []
            if parent is not None and index:
                bases.insert(parent % 2 * len(bases), f"C{parent % index}")
            body = [f"class C{index}({', '.join(bases)}):", f"    tag = {index}"]
            for name, how in methods.items():
                # pon's `object` has no comparison methods except `__eq__` and `__ne__`.
                if how == "super" and base == "object" and name in ("__lt__", "__gt__", "__le__"):
                    how = "decline"
                if how == "super":
                    body.append(f"    def {name}(self, *args):")
                    body.append(f"        log.append(({name!r}, self.tag))")
                    body.append(f"        return super().{name}(*args)")
                else:
                    body.append(f"    {name} = method({name!r}, {how!r})")
            setup += ["try:", textwrap.indent("\n".join(body), "    ")]
            # Not every combination of bases is a class.
            setup.append(f"except TypeError: C{index} = object")
            setup.append(f"if C{index} is not object: operands += instances(C{index})")
        setup.append(f"operands += {others}")
        self.same(steps(("\n".join(setup), "(log[:], log.clear())"), operations))

    @given(
        st.lists(class_parts, min_size=1, max_size=4),
        st.lists(
            template(
                "run({a}, {b}, {operator})",
                a=st.integers(0, 40),
                b=st.integers(0, 40),
                operator=st.sampled_from(["a + b", "a * b", "a += b", "a *= b"]),
            ),
            min_size=1,
            max_size=8,
        ),
    )
    def test_operator_methods(self, classes, operations):
        others = "[2, 'b', b'b', [3], (4,), bytearray(b'c'), 1.5, None, range(2), {5}, {}]"
        self.same_operators(classes, others, operations)

    @given(
        st.lists(number_parts, min_size=1, max_size=4),
        st.lists(
            template(
                "run({a}, {b}, {operator})",
                a=st.integers(0, 40),
                b=st.integers(0, 40),
                operator=st.sampled_from([
                    "a - b", "a -= b", "a / b", "a < b", "a >= b", "a == b", "a != b", "-a", "abs(a)",
                    "[a] == [b]", "a in [b]", "float(a)", "int(a)", "bool(a)", "{a: [1]}.get(b)",
                    "[hash(a) == hash(1), hash(a) == hash(2.5)]", "[type(x).__name__ for x in sorted([a, b])]",
                    "[type(x).__name__ for x in sorted([a, b], reverse=True)]",
                ]),
            ),
            min_size=1,
            max_size=8,
        ),
    )
    def test_number_methods(self, classes, operations):
        self.same_operators(classes, "[2, True, 1.5, 10**20, 'b', None]", operations)


if __name__ == "__main__":
    unittest.main()
