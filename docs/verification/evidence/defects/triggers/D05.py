# Removing an element must not hide others of the same probe chain.
s = {0, 8, 16}          # one home bucket in a table of 8
s.discard(0)
print(8 in s, 16 in s)
s.add(8); s.add(16)
print(len(s), sorted(s))
