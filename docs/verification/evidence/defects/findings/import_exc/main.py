import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
try: import badmod
except Exception as e: print(type(e).__name__, str(e)[:120], 'badmod' in sys.modules)
