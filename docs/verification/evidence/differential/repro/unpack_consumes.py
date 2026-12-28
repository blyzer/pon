it = iter(range(8))
try: a, b = it
except ValueError: pass
print(next(it, "empty"))
