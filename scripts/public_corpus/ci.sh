#!/bin/sh
# Clones one project of projects.tsv at its pinned revision and runs run.sh on it; fails unless
# the report ends with the expected RESULT line. Used by .github/workflows/ci.yml:
#   scripts/public_corpus/ci.sh <name> <work-dir>
# JDK_<version> (e.g. JDK_17) names the home of each extra toolchain the project needs.
# KESTREL_BIN and KESTREL_GRADLE are passed through to run.sh.
set -eu
[ $# -eq 2 ] || { sed -n '2,4p' "$0" >&2; exit 2; }
root=$(cd "$(dirname "$0")/../.." && pwd)
line=$(awk -F '\t' -v n="$1" '$1 == n' "$root/scripts/public_corpus/projects.tsv")
[ -n "$line" ] || { echo "no project $1 in projects.tsv" >&2; exit 2; }
repo=$(printf '%s' "$line" | cut -f2)
rev=$(printf '%s' "$line" | cut -f3)
expected=$(printf '%s' "$line" | cut -f4)
jdks=$(printf '%s' "$line" | cut -f5)
max_extra=$(printf '%s' "$line" | cut -f6)
max_missed=$(printf '%s' "$line" | cut -f7)
dir=$2/$1
if [ ! -d "$dir/.git" ]; then
    git init -q "$dir"
    git -C "$dir" remote add origin "$repo"
fi
git -C "$dir" fetch -q --depth 1 origin "$rev"
git -C "$dir" checkout -q --force "$rev"
paths=
if [ "$jdks" != - ]; then
    for v in $(printf '%s' "$jdks" | tr , ' '); do
        home=$(eval "printf '%s' \"\${JDK_$v:-}\"")
        [ -n "$home" ] || { echo "$1 needs a JDK $v toolchain: set JDK_$v" >&2; exit 2; }
        paths=${paths:+$paths,}$home
    done
fi
set +e
GRADLE_ARGS=${paths:+-Porg.gradle.java.installations.paths=$paths} "$root/scripts/public_corpus/run.sh" "$dir"
set -e
result=$(tail -1 "$dir/build/kestrel-public-corpus/report.txt")
[ "$result" = "RESULT: $expected" ] || { echo "$1: $result, expected RESULT: $expected" >&2; exit 1; }
echo "$1: $result"
# Lint: kestrel's findings against the project's own detekt, compared with the budget of projects.tsv
# (extra and missed findings; `-` for a project without detekt tasks).
lint=$dir/build/kestrel-public-corpus/lint_report.txt
if [ "$max_extra" = - ]; then
    [ ! -f "$lint" ] || { echo "$1: has detekt tasks but no lint budget in projects.tsv: $(tail -1 "$lint")" >&2; exit 1; }
    exit 0
fi
[ -f "$lint" ] || { echo "$1: no lint report (no detekt task ran)" >&2; exit 1; }
# Maven Central sometimes answers a dependency request of the detekt classpath with "not found"
# on hosted runners (seen once for detekt-cli's dependencies): one retry of that step only.
if [ "$(tail -1 "$lint")" = "LINT: untrustworthy run" ] && grep -q "Could not resolve all files" "$dir/build/kestrel-public-corpus/detekt.log"; then
    echo "$1: the detekt classpath did not resolve; retrying the detekt step once" >&2
    GRADLE_ARGS=${paths:+-Porg.gradle.java.installations.paths=$paths} STEPS="detekt diff" "$root/scripts/public_corpus/run.sh" "$dir" > /dev/null || true
fi
summary=$(tail -1 "$lint")
echo "$1: $summary"
extra=$(printf '%s' "$summary" | sed -nE 's/^LINT: .* extra ([0-9]+) missed ([0-9]+)$/\1/p')
missed=$(printf '%s' "$summary" | sed -nE 's/^LINT: .* extra ([0-9]+) missed ([0-9]+)$/\2/p')
if [ -z "$extra" ]; then
    echo "$1: lint comparison not trustworthy: $summary" >&2
    [ -z "${KESTREL_LINT_GATE:-}" ] || exit 1
    exit 0
fi
# Lint parity is informational (kotlinc compatibility is what gates; docs/STATUS.md): a change of
# the differences is reported, never fails the job. KESTREL_LINT_GATE=1 makes the budget blocking.
if [ "$extra" -gt "$max_extra" ] || [ "$missed" -gt "$max_missed" ]; then
    echo "$1: lint differences above the budget (extra <= $max_extra, missed <= $max_missed)" >&2
    [ -z "${KESTREL_LINT_GATE:-}" ] || exit 1
elif [ "$extra" -lt "$max_extra" ] || [ "$missed" -lt "$max_missed" ]; then
    echo "$1: lint differences below the budget: lower it in projects.tsv to $extra / $missed"
fi
