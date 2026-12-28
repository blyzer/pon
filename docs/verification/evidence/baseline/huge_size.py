"""Evaluate one expression with a huge size, e.g. `huge_size.py "bytes(1 << 62)"`.

CPython raises MemoryError. Run each case in its own process with a memory limit.
Cases used: bytearray(1 << 62), bytes(1 << 62), 1 << (1 << 40), "a".ljust(1 << 62),
"a".zfill(1 << 62), format(1, "9999999999999d"), [0] * (1 << 62), "a" * (1 << 62)
"""
import sys

try:
    eval(sys.argv[1])
    print("no error")
except BaseException as error:
    print(type(error).__name__)
