import subprocess, sys, tempfile, os
forms = {"int": "import sys; sys.exit(7)", "None": "import sys; sys.exit()", "text": "import sys; sys.exit('msg')",
 "raise": "raise SystemExit(7)", "in function": "import sys\ndef f(): sys.exit(7)\nf()",
 "finally": "import sys\ntry: sys.exit(7)\nfinally: print('f')", "atexit": "import sys,atexit\natexit.register(print,'a')\nsys.exit(7)",
 "uncaught": "raise ValueError(1)", "os._exit": "import os; os._exit(7)", "256+7": "import sys; sys.exit(263)", "-1": "import sys; sys.exit(-1)"}
binary = sys.argv[1:]
for name, source in forms.items():
    with tempfile.NamedTemporaryFile("w", suffix=".py", delete=False) as f: f.write(source)
    p = subprocess.run([*binary, f.name], capture_output=True, text=True, timeout=30); os.unlink(f.name)
    print(name, p.returncode, repr(p.stdout), repr(p.stderr[-60:]))
