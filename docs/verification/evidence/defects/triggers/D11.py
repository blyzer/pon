# Run with PON_OPTIMIZE=1 PON_SYNC_TIERUP=1.
def shift(a, b): return a >> b
for i in range(50): shift(i, 3)
print(shift(5, 63), shift(5, 64), shift(5, 65), shift(-5, 64))
