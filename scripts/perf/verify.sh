#!/bin/sh
# Output gate for a performance change: runs the same sequence of `kestrel check` runs with a
# baseline and a candidate binary on one workload and requires byte-identical stdout and exit
# codes at every step, and, per binary, cached output equal to uncached output. Steps: cold,
# unchanged (text, checkstyle, JSON), signature edit, body edit on top, the same uncached (text,
# checkstyle), both reverted, the same uncached. Every run of both binaries must complete (exit
# 0 or 1 and the closing "cache:" line on stderr). The edited file is backed up first and put
# back on any exit. Run it under scripts/heavy.sh.
# Usage: verify.sh <workload> <out-dir> <base-binary> <candidate-binary>
set -u
w=$1; o=$2; base=$3; cand=$4
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$o"
fail=0

target=$(python3 -I "$here/edit.py" "$w" path) || exit 1
cp -p "$target" "$o/edit-target.orig" || exit 1
# Put the file back on any exit; a failed restore fails the gate (exit 3), never hides.
restore() {
  if ! cp -p "$o/edit-target.orig" "$target" || ! cmp -s "$o/edit-target.orig" "$target"; then
    echo "RESTORE failed: $target (the original is $o/edit-target.orig)" >&2
    exit 3
  fi
}
trap restore EXIT
trap 'exit 130' INT TERM HUP

run() { # label binary step [args]
  label=$1; bin=$2; step=$3; shift 3
  "$bin" check "$w" "$@" > "$o/$label-$step.out" 2> "$o/$label-$step.err"
  echo $? > "$o/$label-$step.rc"
}
edit() { python3 -I "$here/edit.py" "$w" "$1" || exit 1; }

for side in base cand; do
  if [ $side = base ]; then bin=$base; else bin=$cand; fi
  rm -rf "$w/build/kestrel/go-cache"; run $side "$bin" cold
  run $side "$bin" unchanged
  run $side "$bin" unchanged-cs --checkstyle
  run $side "$bin" unchanged-json --format=json
  edit sig; run $side "$bin" sig
  edit body; run $side "$bin" sigbody
  rm -rf "$w/build/kestrel/go-cache"; run $side "$bin" sigbody-uncached
  run $side "$bin" sigbody-cs --checkstyle
  rm -rf "$w/build/kestrel/go-cache"; run $side "$bin" sigbody-cs-uncached --checkstyle
  run $side "$bin" sigbody-json --format=json
  rm -rf "$w/build/kestrel/go-cache"; run $side "$bin" sigbody-json-uncached --format=json
  edit sig; edit body; run $side "$bin" revert
  rm -rf "$w/build/kestrel/go-cache"; run $side "$bin" revert-uncached
done
if ! cmp -s "$o/edit-target.orig" "$target"; then echo "EDIT not reverted: $target"; fail=1; fi

same() { # file-a file-b
  if ! cmp -s "$1" "$2"; then echo "DIFF $(basename "$1") $(basename "$2")"; fail=1; fi
}
for f in "$o"/base-*.out "$o"/base-*.rc; do
  same "$f" "$o/cand-${f##*/base-}"
done
for side in base cand; do
  same "$o/$side-sigbody.out" "$o/$side-sigbody-uncached.out"
  same "$o/$side-sigbody-cs.out" "$o/$side-sigbody-cs-uncached.out"
  same "$o/$side-sigbody-json.out" "$o/$side-sigbody-json-uncached.out"
  same "$o/$side-revert.out" "$o/$side-cold.out"
  same "$o/$side-revert-uncached.out" "$o/$side-cold.out"
  same "$o/$side-unchanged.out" "$o/$side-cold.out"
done
if grep -l 'panic\|internal error' "$o"/*.err; then fail=1; fi
for f in "$o"/base-*.rc "$o"/cand-*.rc; do
  case $(cat "$f") in 0|1) ;; *) echo "EXIT $(basename "$f") $(cat "$f")"; fail=1 ;; esac
done
for f in "$o"/base-*.err "$o"/cand-*.err; do
  grep -q '^cache: ' "$f" || { echo "INCOMPLETE $(basename "$f") (no closing cache: line)"; fail=1; }
done
echo "steps $(ls "$o"/cand-*.out | wc -l | tr -d ' '), output lines $(cat "$o"/cand-*.out | wc -l | tr -d ' '), cold lines $(wc -l < "$o/cand-cold.out" | tr -d ' '), exit codes $(cat "$o"/cand-*.rc | sort | uniq -c | tr -s ' \n' ' ')"
echo "identical=$((1 - fail))"
exit $fail
