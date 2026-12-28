# Dead objects with __del__ postpone their own collection: with a constant set
# of live objects, every cycle needs more garbage than the one before.
import sys
class C:
    def __init__(self, n): self.n = n
    def __del__(self): pass
keep = [[n] for n in range(1_500_000)]
def peak():
    for line in open("/proc/self/status"):
        if line.startswith("VmHWM"): return int(line.split()[1]) // 1024
start = peak(); seen = []
for step in range(14):
    for i in range(500_000): C(i)
    seen.append(peak() - start)
print("peak MiB above the start:", seen, file=sys.stderr)
print("growth in the second half", "small" if seen[-1] < 1.25 * seen[6] else "large")
