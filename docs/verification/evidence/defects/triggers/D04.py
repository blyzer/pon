# Threads that stop for collections must always be woken again.
import gc, threading, time
stop = False; counts = [0] * 3
def spin(k):
    while not stop: counts[k] += 1
threads = [threading.Thread(target=spin, args=(k,), daemon=True) for k in range(3)]
for t in threads: t.start()
end = time.monotonic() + 20; rounds = 0
while time.monotonic() < end: gc.collect(); rounds += 1
before = counts[:]; time.sleep(1); after = counts[:]
stop = True
stuck = sum(a == b for a, b in zip(before, after))
import sys; print("collections", rounds, "stuck threads", stuck, file=sys.stderr)
print("all woken" if not stuck else "a thread never woke up", flush=True)
import os; os._exit(bool(stuck))
