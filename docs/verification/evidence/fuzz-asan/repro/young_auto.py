# The same without any gc call: automatic collections only.
def garbage():
    for i in range(1_500_000): (i, i)        # about 1.5 collections' worth
def work():
    table = dict.fromkeys(range(20_000)); garbage()
    return [table]
for i in range(6): work(); garbage(); print("round", i, flush=True)
print("ok")
