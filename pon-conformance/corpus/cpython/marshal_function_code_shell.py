import marshal


def sample(left, /, right=2, *, extra=3, **kwargs):
    return left + right + extra + len(kwargs)


original = sample.__code__
restored = marshal.loads(marshal.dumps(original))
for name in (
    "co_name",
    "co_argcount",
    "co_posonlyargcount",
    "co_kwonlyargcount",
    "co_nlocals",
    "co_flags",
    "co_varnames",
    "co_filename",
):
    assert getattr(restored, name) == getattr(original, name), name

try:
    marshal.dumps(original, allow_code=False)
except ValueError:
    print("code-disabled")
else:
    raise AssertionError("marshal.dumps(..., allow_code=False) accepted a code object")

print("function-code-shell-marshal-ok")