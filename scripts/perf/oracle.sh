#!/bin/sh
# Optimization oracle over several workloads (the equivalence gate of every performance phase;
# the kotlinc gate is the checker conformance suite). For each workload:
#   - cold, in text, checkstyle and JSON: baseline and candidate stdout and exit codes
#     byte-identical, then a cached (unchanged) run of each equal to its cold run;
#   - --fix on two copies of the workload (APFS clones where possible, the model rewritten to
#     the copy's paths): the same stdout, exit code and rewritten sources;
#   - verify.sh where its edit target exists (cached runs, edits, reverts);
#   - determinism.sh on the candidate (output independent of GOMAXPROCS and repetition).
# Every run of both binaries must complete: exit 0 or 1, the closing "cache:" line on stderr,
# no panic. Run it under scripts/heavy.sh.
# Usage: oracle.sh <out-dir> <base-binary> <candidate-binary> <workload>...
set -u
o=$1; base=$2; cand=$3; shift 3
here=$(cd "$(dirname "$0")" && pwd)
fail=0
[ $# -gt 0 ] || { echo "no workload"; exit 2; }

completed() { # err-file rc-file label
  case $(cat "$2") in 0|1) ;; *) echo "EXIT $3 $(cat "$2")"; fail=1 ;; esac
  grep -q '^cache: ' "$1" || { echo "INCOMPLETE $3"; fail=1; }
  if grep -q 'panic\|internal error' "$1"; then echo "PANIC $3"; fail=1; fi
}

for w in "$@"; do
  n=$(basename "$w")
  d="$o/$n"
  mkdir -p "$d"
  echo "== $n"
  for fmt in text checkstyle json; do
    for side in base cand; do
      if [ $side = base ]; then bin=$base; else bin=$cand; fi
      for step in cold warm; do
        [ $step = cold ] && rm -rf "$w/build/ktrs/go-cache"
        f="$d/$step-$side-$fmt"
        "$bin" check "$w" --format=$fmt > "$f.out" 2> "$f.err"
        echo $? > "$f.rc"
        completed "$f.err" "$f.rc" "$n $step $side $fmt"
      done
      cmp -s "$d/cold-$side-$fmt.out" "$d/warm-$side-$fmt.out" || { echo "DIFF cached $side $fmt"; fail=1; }
    done
    if cmp -s "$d/cold-base-$fmt.out" "$d/cold-cand-$fmt.out" && cmp -s "$d/cold-base-$fmt.rc" "$d/cold-cand-$fmt.rc"; then
      echo "cold $fmt identical ($(wc -l < "$d/cold-cand-$fmt.out" | tr -d ' ') lines, exit $(cat "$d/cold-cand-$fmt.rc"))"
    else
      echo "cold $fmt DIFF"; fail=1
    fi
  done
  # --fix rewrites sources: run it on copies.
  for side in base cand; do
    if [ $side = base ]; then bin=$base; else bin=$cand; fi
    rm -rf "$d/fix-$side"
    cp -cR "$w" "$d/fix-$side" 2> /dev/null || cp -R "$w" "$d/fix-$side" || { echo "COPY failed"; fail=1; continue; }
    rm -rf "$d/fix-$side/build/ktrs/go-cache"
    # The model names files by absolute path: point it at the copy, and never run --fix while
    # it still names the original (that would rewrite the workload itself).
    m="$d/fix-$side/build/ktrs/model.json"
    sed "s#$w#$d/fix-$side#g" "$m" > "$m.tmp" && mv "$m.tmp" "$m"
    if grep -q "\"$w[/\"]" "$m"; then echo "FIX skipped: the model still names $w"; fail=1; continue; fi
    "$bin" check "$d/fix-$side" --fix > "$d/fix-$side.out" 2> "$d/fix-$side.err"
    echo $? > "$d/fix-$side.rc"
    completed "$d/fix-$side.err" "$d/fix-$side.rc" "$n fix $side"
    sed "s#$d/fix-$side#WORKLOAD#g" "$d/fix-$side.out" > "$d/fix-$side.norm"
  done
  if cmp -s "$d/fix-base.norm" "$d/fix-cand.norm" && cmp -s "$d/fix-base.rc" "$d/fix-cand.rc" &&
    diff -rq -x build -x .git -x .gradle "$d/fix-base" "$d/fix-cand" > "$d/fix.diff"; then
    echo "fix identical"
  else
    echo "fix DIFF (see $d/fix.diff)"; fail=1
  fi
  rm -rf "$d/fix-base" "$d/fix-cand"
  if python3 -I "$here/edit.py" "$w" path > /dev/null 2>&1; then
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
