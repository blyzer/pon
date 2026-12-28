import gc, threading
done = []
class A:
    def __del__(self):
        t = threading.Thread(target=lambda: done.append(1)); t.start(); t.join()
def make():
    a = A(); a.me = a
make()
for i in range(3): gc.collect()
print("joined", done)
