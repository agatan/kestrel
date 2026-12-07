#!/bin/sh
# Instruction count of a cold `kestrel check` (contract C4 regression gate, docs/STATUS.md P3):
# counts the instructions the kestrel process executes with valgrind's cachegrind (Linux), on one
# thread so that the count does not depend on scheduling, without the incremental cache.
#   scripts/ci/instruction_count.sh <kestrel binary> <project-dir> [budget-name]
# With a budget name, compares the count with scripts/ci/instruction_budget.tsv (`name TAB count`):
# fails above count * (1 + KESTREL_INSTRUCTION_TOLERANCE, default 0.03) and says when it is more than
# that below (lower the budget then).
set -eu
[ $# -ge 2 ] || { sed -n '2,8p' "$0" >&2; exit 2; }
root=$(cd "$(dirname "$0")/../.." && pwd)
kestrel=$1
project=$2
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
rm -rf "$project/build/kestrel/go-cache"
set +e
GOMAXPROCS=1 valgrind --tool=cachegrind --cache-sim=no --cachegrind-out-file="$tmp/cg.out" \
    "$kestrel" check "$project" --builtin-rules all > "$tmp/out" 2> "$tmp/err"
rc=$?
set -e
[ $rc -le 1 ] || { tail -30 "$tmp/err" >&2; echo "kestrel check exited $rc under valgrind" >&2; exit 1; }
count=$(sed -nE 's/^summary: ([0-9]+).*/\1/p' "$tmp/cg.out")
[ -n "$count" ] || { echo "no summary line in the cachegrind output" >&2; exit 1; }
echo "instructions: $count"
[ $# -ge 3 ] || exit 0
budget=$(awk -F '\t' -v n="$3" '$1 == n { print $2 }' "$root/scripts/ci/instruction_budget.tsv")
[ -n "$budget" ] || { echo "no budget named $3 in scripts/ci/instruction_budget.tsv" >&2; exit 1; }
python3 -I - "$count" "$budget" "${KESTREL_INSTRUCTION_TOLERANCE:-0.03}" <<'PY'
import sys
count, budget, tol = int(sys.argv[1]), int(sys.argv[2]), float(sys.argv[3])
change = count / budget - 1
print(f"budget: {budget} ({change:+.2%})")
if change > tol:
    sys.exit(f"instruction count {change:+.2%} above the budget (tolerance {tol:.0%}); find the regression, or raise the budget with a reason in the commit")
if change < -tol:
    print(f"instruction count {change:+.2%} below the budget: lower it in scripts/ci/instruction_budget.tsv to {count}")
PY
