last = "unset"
x = [last for v in (1, 2, 3) if (last := v)]
print(x, last)
def f():
    [y := v for v in (1, 2)]
    return y
print(f())
