import threading, time
def f():
    time.sleep(0.5); print("worker finished", flush=True)
threading.Thread(target=f).start()
print("main done", flush=True)
