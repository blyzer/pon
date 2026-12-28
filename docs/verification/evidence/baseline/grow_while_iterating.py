for name, make, grow in (("dict", lambda: {1:1,2:2}, lambda c: c.__setitem__(len(c)+5, 1)), ("set", lambda: {1,2}, lambda c: c.add(len(c)+5))):
    c = make(); n = 0
    try:
        for k in c:
            n += 1
            if n < 5: grow(c)
        print(name, "no error", n)
    except RuntimeError as e: print(name, e)
