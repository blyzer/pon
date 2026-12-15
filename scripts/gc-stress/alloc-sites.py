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
    """One addr2line run for all offsets; `-a` marks where each address starts."""
    result = {}
    if not offsets:
        return result
    out = subprocess.run(["addr2line", "-a", "-C", "-f", "-i", "-e", binary, *offsets],
                         capture_output=True, text=True, check=True).stdout.split("\n")
    current = None
    lines = []

    def flush():
        if current is not None:
            result[current] = list(zip(lines[0::2], lines[1::2]))

    for line in out:
        if line.startswith("0x") and " " not in line:
            flush()
            current = line
            lines = []
        elif line:
            lines.append(line)
    flush()
    # `-a` prints addresses zero padded, so key by the numeric value.
    return {hex(int(k, 16)): v for k, v in result.items()}


def rollup(args):
    """Aggregate a PON_ALLOC_SITES_FILE dump: every sampled stack, summed by owner."""
    rows = []
    offsets = set()
    for line in open(args.report):
        parts = line.split()
        if len(parts) < 4:
            continue
        frames = [p.split("+")[1] for p in parts[3:] if "+" in p]
        rows.append((int(parts[0]), int(parts[1]), int(parts[2]), frames))
        offsets.update(frames)
    table = resolve(args.binary, sorted(offsets))

    def names(frames):
        out = []
        for off in frames:
            for func, _loc in table.get(off, []):
                out.append(func)
        return out

    totals = {}
    live_all = 0
    for live, samples, total, frames in rows:
        live_all += live
        fn = names(frames)
        while len(fn) > 1 and any(n in fn[0] for n in NOISE):
            fn = fn[1:]
        key = fn[0] if args.by == "leaf" else " <- ".join(fn[:2])
        entry = totals.setdefault(key, [0, 0, 0])
        entry[0] += live
        entry[1] += samples
        entry[2] += total
    mib = 1 << 20
    print(f"{len(rows)} sampled stacks, ~{live_all / mib:.0f} MiB live in samples")
    for key, (live, samples, total) in sorted(totals.items(), key=lambda kv: -kv[1][0])[:args.top]:
        print(f"  ~{live / mib:8.1f} MiB live ({100 * live / max(live_all, 1):4.1f}%) {samples:7} samples  {key[:150]}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("binary")
    ap.add_argument("report")
    ap.add_argument("--last", action="store_true")
    ap.add_argument("--frames", type=int, default=4, help="resolved frames to show per site")
    ap.add_argument("--by", choices=["site", "leaf", "caller"], default="site",
                    help="'leaf' and 'caller' roll a PON_ALLOC_SITES_FILE dump up by the function that "
                         "asked for the memory (or it plus its caller)")
    ap.add_argument("--top", type=int, default=25)
    args = ap.parse_args()
    if args.by != "site":
        rollup(args)
        return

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
