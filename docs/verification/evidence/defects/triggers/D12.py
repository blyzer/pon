# Raising the handled exception again must not make it its own context.
try:
    try: raise ValueError("x")
    except ValueError as e: raise e
except ValueError as e: print(e.__context__ is e, e.__context__)
