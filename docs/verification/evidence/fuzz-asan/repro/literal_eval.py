import ast, threading, sys
n = int(sys.argv[1])
def go():
    try: ast.literal_eval("[" * n + "]" * n); print("ok")
    except (SyntaxError, MemoryError, RecursionError, ValueError) as e: print(type(e).__name__, str(e)[:50])
if len(sys.argv) > 2: t = threading.Thread(target=go); t.start(); t.join()
else: go()
