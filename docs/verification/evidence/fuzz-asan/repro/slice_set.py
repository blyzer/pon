import marshal
print({slice(1, 2)}, [slice(1, 2)])
try: print(marshal.dumps({slice(1, 2)}))
except ValueError as e: print("ValueError:", e)
