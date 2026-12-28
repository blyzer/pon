import _thread, threading, time
r=[]
def w():
    try: _thread.interrupt_main(); time.sleep(.2); r.append("worker ok")
    except KeyboardInterrupt: r.append("worker got KeyboardInterrupt")
t=threading.Thread(target=w)
try: t.start(); t.join(); time.sleep(.2)
except KeyboardInterrupt: r.append("main got KeyboardInterrupt")
print(r)
