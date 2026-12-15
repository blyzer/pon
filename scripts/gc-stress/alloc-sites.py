#!/usr/bin/env python3
"""Resolve the `module+0xoffset` frames of a PON_GC_STATS=2 allocation-site table.

    PON_GC_STATS=2 pon run script.py 2> stats.txt      # pon built with --features alloc-stats
    scripts/gc-stress/alloc-sites.py path/to/pon stats.txt [--last] [--frames N]

The binary needs symbols. The release profile strips them, so build the
diagnostic binary with
    CARGO_PROFILE_RELEASE_STRIP=false CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
        cargo build --release -p pon --features alloc-stats

By default the last report in the file is resolved (`--last` is the default; the
flag is accepted for clarity). Frames from the allocator itself and from
`alloc`/`core` plumbing are dropped, so each site starts at the code that asked
for the memory.
"""
import argparse
import re
import subprocess
import sys

FRAME = re.compile(r"^\s+(\S+)\+(0x[0-9a-f]+)(?:\s+\S+)?\s*$")
SITE = re.compile(r"^\s+~")
NOISE = ("allocstats", "allocsites", "__rust_alloc", "__rust_realloc", "alloc::alloc::",
         "alloc::raw_vec", "alloc::vec::", "alloc::string", "alloc::boxed", "core::",
         "RawVec", "finish_grow", "do_reserve_and_handle", "grow_one", "reserve")


def resolve(binary, offsets):
    """addr2line one address at a time: `-i` prints a variable number of lines."""
    result = {}
    for off in offsets:
        res = subprocess.run(["addr2line", "-C", "-f", "-i", "-e", binary, off],
                             capture_output=True, text=True, check=True).stdout.strip().split("\n")
        result[off] = list(zip(res[0::2], res[1::2]))
    return result


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("binary")
    ap.add_argument("report")
    ap.add_argument("--last", action="store_true")
    ap.add_argument("--frames", type=int, default=4, help="resolved frames to show per site")
    args = ap.parse_args()

    lines = open(args.report, errors="replace").read().split("\n")
    starts = [i for i, l in enumerate(lines) if "malloc live by allocation site" in l]
    if not starts:
        sys.exit("no allocation-site table in the report (needs PON_GC_STATS=2 and an alloc-stats build)")
    block = lines[starts[-1]:]
    end = next((i for i, l in enumerate(block[1:], 1) if l.startswith("[pon-gc")), len(block))
    block = block[:end]

    offsets = sorted({m.group(2) for l in block if (m := FRAME.match(l))})
    table = resolve(args.binary, offsets)

    shown = 0
    for line in block:
        if SITE.match(line) or "malloc live by allocation site" in line:
            print(line)
            shown = 0
            continue
        m = FRAME.match(line)
        if not m:
            continue
        for func, loc in table.get(m.group(2), []):
            if any(n in func for n in NOISE) and shown == 0:
                continue
            if shown < args.frames:
                print(f"        {func}  ({loc.rsplit('/', 3)[-1] if '/' in loc else loc})")
                shown += 1


if __name__ == "__main__":
    main()
