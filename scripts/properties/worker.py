"""Runs programs for test_against_cpython.py, one `repr` per input line."""

import sys

for line in sys.stdin:
    namespace = {}
    try:
        exec(eval(line), namespace)
        result = namespace["out"]
    except BaseException as error:
        result = "raised", type(error).__name__
    print(ascii(result), flush=True)
