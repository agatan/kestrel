#!/bin/sh
# Determinism gate: runs one binary cold on one workload under several GOMAXPROCS values,
# several times each, and requires byte-identical stdout (text and checkstyle) and exit codes
# across all runs. Results must not depend on scheduling or on the order in which goroutines
# win the races of the concurrent caches. Run it under scripts/heavy.sh.
# Usage: determinism.sh <workload> <out-dir> <binary> [repetitions (3)] [procs ("1 2 4 12")]
set -u
w=$1; o=$2; bin=$3; reps=${4:-3}; procs=${5:-"1 2 4 12"}
mkdir -p "$o"
fail=0
first=""
for p in $procs; do
  r=1
  while [ "$r" -le "$reps" ]; do
    for fmt in text checkstyle; do
      args=""
      [ $fmt = checkstyle ] && args=--checkstyle
      label="p$p-r$r-$fmt"
      rm -rf "$w/build/ktrs/go-cache"
      GOMAXPROCS=$p "$bin" check "$w" $args > "$o/$label.out" 2> "$o/$label.err"
      echo $? > "$o/$label.rc"
      case $(cat "$o/$label.rc") in 0|1) ;; *) echo "EXIT $label $(cat "$o/$label.rc")"; fail=1 ;; esac
      if grep -l 'panic\|internal error' "$o/$label.err" > /dev/null; then echo "PANIC $label"; fail=1; fi
      ref="$o/p$(echo $procs | cut -d' ' -f1)-r1-$fmt"
      if [ "$label" != "$(basename "$ref")" ]; then
        cmp -s "$ref.out" "$o/$label.out" || { echo "DIFF $label.out"; fail=1; }
        cmp -s "$ref.rc" "$o/$label.rc" || { echo "DIFF $label.rc"; fail=1; }
      fi
    done
    r=$((r + 1))
  done
done
echo "runs $(ls "$o"/*.out | wc -l | tr -d ' '), text lines $(wc -l < "$o/p$(echo $procs | cut -d' ' -f1)-r1-text.out" | tr -d ' ')"
echo "deterministic=$((1 - fail))"
exit $fail
