# One call site, two classes, two threads. c1.py ROUNDS WAIT PAUSE
import threading, sys, time
class A:
    tag = "A"
class B:
    tag = "B"
def site(o):
    return o.tag
stop = False
def writer(b, pause):
    while not stop:
        site(b)
        if pause: time.sleep(pause)
def reader(a, rounds, site):
    wrong = 0
    for i in range(rounds):
        r = site(a)
        if r != "A":
            wrong += 1
            print("WRONG: A().tag gives", repr(r), "in round", i, flush=True)
    return wrong
rounds, wait, pause = int(sys.argv[1]), float(sys.argv[2]), float(sys.argv[3])
t = threading.Thread(target=writer, args=(B(), pause))
t.start()
print("ready", flush=True)
time.sleep(wait)
start = time.time()
wrong = reader(A(), rounds, site)
stop = True
t.join()
print("wrong", wrong, "of", rounds, "in", round(time.time() - start, 1), "s")
