#!/bin/sh
# Determinism gate: runs one binary cold on one workload under several GOMAXPROCS values,
# several times each, in text, checkstyle and JSON, and requires byte-identical stdout and exit
# codes across all runs of a format. Results must not depend on scheduling or on the order in
# which goroutines win the races of the concurrent caches. Every run must complete (exit 0 or
# 1, the closing "cache:" line on stderr, no panic). Run it under scripts/heavy.sh.
# Usage: determinism.sh <workload> <out-dir> <binary> [repetitions (3)] [procs ("1 2 4 12")]
set -u
w=$1; o=$2; bin=$3; reps=${4:-3}; procs=${5:-"1 2 4 12"}
mkdir -p "$o"
fail=0
runs=0
first=$(echo $procs | cut -d' ' -f1)
for p in $procs; do
  r=1
  while [ "$r" -le "$reps" ]; do
    for fmt in text checkstyle json; do
      label="p$p-r$r-$fmt"
      rm -rf "$w/build/kestrel/go-cache"
      GOMAXPROCS=$p "$bin" check "$w" --format=$fmt > "$o/$label.out" 2> "$o/$label.err"
      echo $? > "$o/$label.rc"
      runs=$((runs + 1))
      case $(cat "$o/$label.rc") in 0|1) ;; *) echo "EXIT $label $(cat "$o/$label.rc")"; fail=1 ;; esac
      grep -q '^cache: ' "$o/$label.err" || { echo "INCOMPLETE $label"; fail=1; }
      if grep -q 'panic\|internal error' "$o/$label.err"; then echo "PANIC $label"; fail=1; fi
      ref="$o/p$first-r1-$fmt"
      if [ "$label" != "p$first-r1-$fmt" ]; then
        cmp -s "$ref.out" "$o/$label.out" || { echo "DIFF $label.out"; fail=1; }
        cmp -s "$ref.rc" "$o/$label.rc" || { echo "DIFF $label.rc"; fail=1; }
      fi
    done
    r=$((r + 1))
  done
done
[ "$runs" -gt 0 ] || { echo "no runs"; fail=1; }
echo "runs $runs, text lines $(wc -l < "$o/p$first-r1-text.out" | tr -d ' ')"
echo "deterministic=$((1 - fail))"
exit $fail
