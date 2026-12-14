"""Summarize cpython-full results without changing the runner's verdicts."""

import json
import re
import sys
from collections import Counter
from pathlib import Path


def category(row):
    detail = row.get("detail", "").lower()
    if detail.startswith(("oracle:", "python3.14 reference")):
        return "Reference interpreter"
    if "timed out" in detail:
        return "Timeout"
    if "killed by a signal" in detail or "panicked at" in detail:
        return "Crash"
    if "memoryerror" in detail or "out of memory" in detail:
        return "Memory"
    if "importerror" in detail or "modulenotfounderror" in detail:
        return "Imports"
    name = row["module"].split(".")[1].removeprefix("test_")
    for area, prefixes in [
        ("Concurrency", ("thread", "_thread", "concurrent", "asyncio", "multiprocessing")),
        ("Memory", ("gc", "weakref", "tracemalloc", "finalization")),
        ("Native extensions", ("capi", "ctypes", "cext", "limitedcapi")),
        ("Imports", ("import", "pkgutil", "zipimport")),
        ("Language semantics", ("grammar", "syntax", "scope", "class", "dict", "list",
                                "exception", "generator", "builtins", "function", "operator")),
    ]:
        if name.startswith(prefixes):
            return area
    if "outcome block malformed" in detail:
        return "Incomplete test output"
    return "Standard library / other"


def diagnostic(row):
    """Prefer the innermost source module and exception over import wrappers."""
    detail = row.get("detail", "")
    modules = re.findall(r"failed to execute source module '([\w.]+)'", detail)
    errors = re.findall(r"\b([A-Za-z]+(?:Error|Exception)):", detail)
    if not errors:
        return None
    return (modules[-1] if modules else "(unknown)", errors[-1])


def report(data):
    # A truncated or hand-edited file must fail as a bad scoreboard, not a KeyError.
    if (
        not isinstance(data, dict)
        or not all(key in data for key in ("suite", "cpython_tag", "summary", "records"))
        or not isinstance(data["records"], (list, tuple))
        or not isinstance(data["summary"], dict)
        or not all(isinstance(row, dict) and "module" in row and "status" in row
                   for row in data["records"])
    ):
        raise ValueError("malformed scoreboard")
    rows = data["records"]
    if data["suite"] != "cpython-full" or data["cpython_tag"] != "v3.14.0":
        raise ValueError("expected cpython-full against v3.14.0")
    counts = Counter(row["status"] for row in rows)
    if counts != Counter(data["summary"]) or len({r["module"] for r in rows}) != len(rows):
        raise ValueError("inconsistent scoreboard")
    groups = {}
    for row in rows:
        if row["status"] in ("fail", "unsupported"):
            groups.setdefault(category(row), []).append(row)
    if len(rows) == counts["excluded"] + len(groups.get("Reference interpreter", [])):
        raise ValueError("no modules reached Pon")
    print("## CPython 3.14.0 differential results\n")
    print(" · ".join(f"{n} {key}" for key, n in data["summary"].items()))
    empty = [r["module"] for r in rows if r.get("detail") == "matched without any successful tests"]
    if empty:
        print(f"\n{len(empty)} matches excluded from the floor because no tests succeeded.")
    print("\n### Triage by frequency\n")
    print("Areas are inferred from diagnostics and module names. They are investigation leads.\n")
    print("| Area | Modules | Example |\n|---|---:|---|")
    for area, group in sorted(groups.items(), key=lambda item: (-len(item[1]), item[0])):
        print(f"| {area} | {len(group)} | `{group[0]['module']}` |")
    signatures = Counter(
        signature
        for group in groups.values()
        for row in group
        if not row.get("detail", "").startswith("oracle:")
        if (signature := diagnostic(row))
    )
    if signatures:
        print("\n### Most frequent Pon exceptions\n")
        print("| Innermost module | Exception | Modules affected |\n|---|---|---:|")
        for (name, error), count in signatures.most_common(10):
            print(f"| `{name}` | `{error}` | {count} |")



if __name__ == "__main__":
    report(json.loads(Path(sys.argv[1]).read_text()))
