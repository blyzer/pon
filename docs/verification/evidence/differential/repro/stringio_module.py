import gc, io
S = io.StringIO; before = S.__module__ + ""
for i in range(4): gc.collect()
fill = ["filler-%d" % i for i in range(50000)]
print(S.__module__ == before)
