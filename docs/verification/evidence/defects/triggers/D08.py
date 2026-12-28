# The exit callback and its argument are held only by atexit.
import atexit, gc
def register():
    text = "bye " * 3
    def callback(items): print("callback", text, items)
    atexit.register(callback, [n * 1000 for n in range(3)])
register()
for _ in range(3): gc.collect()
junk = [[n] for n in range(50_000)]
print("end")
