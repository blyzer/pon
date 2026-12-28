# type(PickleBuffer).__module__ is a dead string after a collection.
import gc
from pickle import PickleBuffer
for i in range(4): gc.collect()
fill = ["filler-%d" % i for i in range(20000)]
print(PickleBuffer, PickleBuffer.__module__ == "pickle")
