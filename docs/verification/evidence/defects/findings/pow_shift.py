def r(f):
    try: v = f(); return v if abs(v) < 100 else "big"
    except Exception as e: return type(e).__name__ + ": " + str(e)
print(r(lambda: 1 ** 2**40), r(lambda: 0 ** 2**40), r(lambda: (-1) ** (2**40 + 1)), r(lambda: 5 >> 2**70), r(lambda: -5 >> 2**70), r(lambda: 0 << 2**70))
