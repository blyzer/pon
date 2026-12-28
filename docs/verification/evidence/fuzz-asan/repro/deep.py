import sys
kind, n = sys.argv[1], int(sys.argv[2])
text = {"paren": "(" * n + "1" + ")" * n, "minus": "-" * n + "1", "not": "not " * n + "1", "attr": "a" + ".b" * n,
        "add": "+".join("1" * n), "open": "(" * n, "list": "[" * n + "]" * n, "lambda": "lambda:" * n + "1", "ifs": "1 if 1 else " * n + "1"}[kind]
try:
    code = compile(text, "f", "eval"); print(kind, n, "compiled")
except (SyntaxError, MemoryError, RecursionError) as e: print(kind, n, type(e).__name__, str(e)[:60])
