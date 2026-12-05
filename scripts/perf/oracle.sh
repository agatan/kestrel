#!/bin/sh
# Optimization oracle over several workloads (the equivalence gate of every performance phase;
# the kotlinc gate is the checker conformance suite). For each workload:
#   - cold: baseline and candidate stdout (text and checkstyle) and exit codes byte-identical;
#   - verify.sh on workloads with the detekt-api edit target (cached runs, edits, reverts);
#   - determinism.sh on the candidate (output independent of GOMAXPROCS and repetition).
# Run it under scripts/heavy.sh.
# Usage: oracle.sh <out-dir> <base-binary> <candidate-binary> <workload>...
set -u
o=$1; base=$2; cand=$3; shift 3
here=$(cd "$(dirname "$0")" && pwd)
fail=0
for w in "$@"; do
  n=$(basename "$w")
  d="$o/$n"
  mkdir -p "$d"
  echo "== $n"
  for fmt in text checkstyle; do
    args=""
    [ $fmt = checkstyle ] && args=--checkstyle
    for side in base cand; do
      if [ $side = base ]; then bin=$base; else bin=$cand; fi
      rm -rf "$w/build/ktrs/go-cache"
      "$bin" check "$w" $args > "$d/cold-$side-$fmt.out" 2> "$d/cold-$side-$fmt.err"
      echo $? > "$d/cold-$side-$fmt.rc"
    done
    if cmp -s "$d/cold-base-$fmt.out" "$d/cold-cand-$fmt.out" && cmp -s "$d/cold-base-$fmt.rc" "$d/cold-cand-$fmt.rc"; then
      echo "cold $fmt identical ($(wc -l < "$d/cold-cand-$fmt.out" | tr -d ' ') lines, exit $(cat "$d/cold-cand-$fmt.rc"))"
    else
      echo "cold $fmt DIFF"; fail=1
    fi
  done
  if python3 -I "$here/edit.py" "$w" body > /dev/null 2>&1; then
    python3 -I "$here/edit.py" "$w" body > /dev/null
    sh "$here/verify.sh" "$w" "$d/verify" "$base" "$cand" > "$d/verify.log" 2>&1 || fail=1
    tail -1 "$d/verify.log"
  else
    echo "verify.sh skipped (no detekt-api edit target)"
  fi
  sh "$here/determinism.sh" "$w" "$d/determinism" "$cand" > "$d/determinism.log" 2>&1 || fail=1
  tail -1 "$d/determinism.log"
done
echo "oracle=$((1 - fail))"
exit $fail
