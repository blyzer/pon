import gc, json, re
class A: pass
x = [A() for _ in range(1000)]; gc.collect()
def fib(n): return n if n < 2 else fib(n-1) + fib(n-2)
print(json.dumps({"a": fib(18)}), re.sub("a", "b", "banana"))
