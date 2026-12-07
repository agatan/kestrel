#!/bin/sh
# Optimization oracle over several workloads (the equivalence gate of every performance phase;
# the kotlinc gate is the checker conformance suite). For each workload:
#   - cold, in text, checkstyle and JSON: baseline and candidate stdout and exit codes
#     byte-identical, then a cached (unchanged) run of each with the same output and exit
#     code that analyzes no session again;
#   - --fix on two copies of the workload (APFS clones where possible, the model rewritten to
#     the copy's paths; never run when a symbolic link or a source, project or config path of
#     the model leads outside the copy): the same stdout, exit code and rewritten sources;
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
        [ $step = cold ] && rm -rf "$w/build/kestrel/go-cache"
        f="$d/$step-$side-$fmt"
        "$bin" check "$w" --format=$fmt > "$f.out" 2> "$f.err"
        echo $? > "$f.rc"
        completed "$f.err" "$f.rc" "$n $step $side $fmt"
      done
      # The cached run: the same output and exit code, and no session analyzed again.
      cmp -s "$d/cold-$side-$fmt.out" "$d/warm-$side-$fmt.out" || { echo "DIFF cached $side $fmt"; fail=1; }
      cmp -s "$d/cold-$side-$fmt.rc" "$d/warm-$side-$fmt.rc" || { echo "DIFF cached exit $side $fmt"; fail=1; }
      grep -q '^cache: 0/[0-9]* sessions analyzed' "$d/warm-$side-$fmt.err" || { echo "MISS cached $side $fmt: $(grep '^cache: ' "$d/warm-$side-$fmt.err")"; fail=1; }
    done
    if cmp -s "$d/cold-base-$fmt.out" "$d/cold-cand-$fmt.out" && cmp -s "$d/cold-base-$fmt.rc" "$d/cold-cand-$fmt.rc"; then
      echo "cold $fmt identical ($(wc -l < "$d/cold-cand-$fmt.out" | tr -d ' ') lines, exit $(cat "$d/cold-cand-$fmt.rc"))"
    else
      echo "cold $fmt DIFF"; fail=1
    fi
  done
  # --fix rewrites sources: run it on copies, outside the workload (real paths compared).
  wr=$(cd "$w" && pwd -P) || { echo "FIX skipped: no workload $w"; fail=1; continue; }
  dr=$(cd "$d" && pwd -P) || { echo "FIX skipped: no output directory $d"; fail=1; continue; }
  case "$dr/" in "$wr"/*)
    echo "FIX skipped: the output directory $dr is inside the workload $wr"; fail=1; continue ;;
  esac
  for side in base cand; do
    if [ $side = base ]; then bin=$base; else bin=$cand; fi
    c="$dr/fix-$side"
    rm -rf "$c"
    # The real workload path is copied (cp -R copies a symbolic link given as source as a link).
    cp -cR "$wr" "$c" 2> /dev/null || cp -R "$wr" "$c" || { echo "COPY failed"; fail=1; continue; }
    # The copy itself must be a directory of its own, not a link (to the workload or anywhere).
    if [ -L "$c" ] || [ ! -d "$c" ] || [ "$(cd "$c" && pwd -P)" != "$c" ]; then
      echo "FIX skipped ($side): the copy $c is a link or not a directory of its own"; fail=1; continue
    fi
    # First of all (before anything deletes or writes in the copy): no symbolic link in the
    # copy may lead outside it, or removing the cache or rewriting the model could act there.
    if ! python3 -I - "$c" <<'PY'
import os, sys
copy = os.path.realpath(sys.argv[1])
bad = []
for root, dirs, files in os.walk(copy):
    for n in dirs + files:
        p = os.path.join(root, n)
        if os.path.islink(p):
            r = os.path.realpath(p)
            if r != copy and not r.startswith(copy + os.sep):
                bad.append(p + ' -> ' + r)
if bad:
    sys.exit('links outside the copy:\n  ' + '\n  '.join(bad[:20]))
PY
    then
      echo "FIX skipped ($side): the copy has links leading outside it"; fail=1; continue
    fi
    rm -rf "$c/build/kestrel/go-cache"
    # The model names files by absolute path: point it at the copy (both spellings of the
    # workload's path), and never run --fix while it still names the original (that would
    # rewrite the workload itself) or when the rewrite failed.
    if ! python3 -I - "$c/build/kestrel/model.json" "$w" "$wr" "$c" <<'PY'
import sys
model, logical, real, copy = sys.argv[1:]
text = open(model).read()
for p in sorted({logical.rstrip('/'), real.rstrip('/')}, key=len, reverse=True):
    text = text.replace('"' + p + '"', '"' + copy + '"').replace('"' + p + '/', '"' + copy + '/')
    if ('"' + p + '"') in text or ('"' + p + '/') in text:
        sys.exit('the model still names ' + p)
open(model, 'w').write(text)
PY
    then
      echo "FIX skipped ($side): the model could not be pointed at the copy"; fail=1; continue
    fi
    # --fix writes through symbolic links and to every source the model names: refuse a copy
    # with a link leaving it, or a model naming a source, project or config path outside it.
    if ! python3 -I - "$c/build/kestrel/model.json" "$c" <<'PY'
import json, os, sys
model, copy = sys.argv[1], os.path.realpath(sys.argv[2])
def inside(p):
    r = os.path.realpath(p)
    return r == copy or r.startswith(copy + os.sep)
bad = []
for root, dirs, files in os.walk(copy):
    for n in dirs + files:
        p = os.path.join(root, n)
        if os.path.islink(p) and not inside(p):
            bad.append('link ' + p + ' -> ' + os.path.realpath(p))
m = json.load(open(model))
def check(v, what):
    if isinstance(v, str) and v and not inside(v):
        bad.append(what + ' ' + v)
check(m.get('rootDir'), 'rootDir')
for c in m.get('compilations', []):
    check(c.get('projectDir'), 'projectDir')
    for s in c.get('sources', []):
        check(s, 'compilation source')
for d in m.get('detekt', []):
    check(d.get('basePath'), 'detekt basePath')
    check(d.get('baseline'), 'detekt baseline')
    for s in d.get('sources', []) + d.get('config', []):
        check(s, 'detekt source/config')
if bad:
    sys.exit('outside the copy:\n  ' + '\n  '.join(bad[:20]))
PY
    then
      echo "FIX skipped ($side): the copy reaches outside itself"; fail=1; continue
    fi
    "$bin" check "$c" --fix > "$d/fix-$side.out" 2> "$d/fix-$side.err"
    echo $? > "$d/fix-$side.rc"
    completed "$d/fix-$side.err" "$d/fix-$side.rc" "$n fix $side"
    python3 -I -c 'import sys; sys.stdout.write(open(sys.argv[1]).read().replace(sys.argv[2], "WORKLOAD"))' \
      "$d/fix-$side.out" "$c" > "$d/fix-$side.norm" || { echo "NORMALIZE failed"; fail=1; }
  done
  if cmp -s "$d/fix-base.norm" "$d/fix-cand.norm" && cmp -s "$d/fix-base.rc" "$d/fix-cand.rc" &&
    diff -rq -x build -x .git -x .gradle "$dr/fix-base" "$dr/fix-cand" > "$d/fix.diff"; then
    echo "fix identical"
  else
    echo "fix DIFF (see $d/fix.diff)"; fail=1
  fi
  rm -rf "$dr/fix-base" "$dr/fix-cand"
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
