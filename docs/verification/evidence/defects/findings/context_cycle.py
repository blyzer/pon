# CPython breaks a cycle in the __context__ chain when an exception is raised again.
import traceback, sys
try:
    try: raise ValueError("a")
    except ValueError as a:
        try: raise KeyError("b")
        except KeyError as b: raise a
except ValueError as a:
    chain, e = [], a
    while e is not None and len(chain) < 6: chain.append(type(e).__name__); e = e.__context__
    print(chain, flush=True)
    print(len(traceback.format_exc()) > 0)
