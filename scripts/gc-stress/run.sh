#!/bin/bash
# Runs every case of cover.py under PON_GC_POISON=1 at several PON_GC_STRESS
# periods and compares each case's output with CPython's.
#
#   scripts/gc-stress/run.sh path/to/pon [stress periods...]
#
# Each case builds a value, forces collections, then uses it, so a holder whose
# GC fields the collector cannot see shows up as a wrong value or an abort.
# Needs `python3` for the expected output; PON_STDLIB_PATH may be set by the
# caller to point at the vendored stdlib.
set -u
pon=${1:?usage: run.sh path/to/pon [stress periods...]}
shift
periods=${*:-0 100 10 1}
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

python3 "$here/cover.py" > "$work/expected" || { echo "python3 could not run cover.py" >&2; exit 2; }
cases=$(grep -o '^c_[a-z_0-9]*' "$work/expected" | sort -u)
status=0
for period in $periods; do
	pass=0
	failed=""
	for c in $cases; do
		grep "^$c " "$work/expected" > "$work/exp"
		PON_GC_POISON=1 PON_GC_STRESS=$period timeout 300 "$pon" run "$here/cover.py" "$c" > "$work/out" 2> "$work/err"
		rc=$?
		if [ $rc -eq 0 ] && diff -q "$work/out" "$work/exp" > /dev/null; then
			pass=$((pass + 1))
		else
			failed="$failed $c(rc=$rc)"
			status=1
		fi
	done
	echo "PON_GC_STRESS=$period pass=$pass fail:${failed:- none}"
done
exit $status
