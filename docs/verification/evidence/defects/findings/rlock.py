import threading
lock = threading.RLock()
print("free, non-blocking:", lock.acquire(False)); 
print("owned, non-blocking:", lock.acquire(False)); lock.release(); lock.release()
held, done, seen = threading.Event(), threading.Event(), []
def holder():
    with lock: held.set(); done.wait(5)
t = threading.Thread(target=holder); t.start(); held.wait(5)
for args, kw in (((False,), {}), ((), {"blocking": False}), ((True, 0.05), {})):
    try: seen.append(lock.acquire(*args, **kw))
    except Exception as e: seen.append(type(e).__name__ + ": " + str(e))
done.set(); t.join()
print("held by another thread:", seen)
