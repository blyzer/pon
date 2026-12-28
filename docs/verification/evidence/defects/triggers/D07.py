# In-place set operators replace all elements; the index table must follow.
s = set(range(10)); s &= {7, 8, 9}
print([n in s for n in (7, 8, 9, 0)])
t = set(range(10)); t -= {0, 1, 2}
t.add(9); print(len(t), sorted(t))
