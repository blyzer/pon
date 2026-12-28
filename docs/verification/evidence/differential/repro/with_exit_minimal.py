import threading
lock = threading.Lock()
def f():
    with lock, open("/nonexistent"): pass
try: f()
except OSError: pass
print("lock still held:", lock.locked())
