def f():
    try: raise ValueError(1)
    except ValueError as e: pass
    try: e
    except UnboundLocalError: return "unbound"
    return "still bound: %r" % (e,)
print(f())
