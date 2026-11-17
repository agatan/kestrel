#!/bin/sh
# Clones one project of projects.tsv at its pinned revision and runs run.sh on it; fails unless
# the report ends with the expected RESULT line. Used by .github/workflows/ci.yml:
#   scripts/public_corpus/ci.sh <name> <work-dir>
# JDK_<version> (e.g. JDK_17) names the home of each extra toolchain the project needs.
# KTRS_BIN and KTRS_GRADLE are passed through to run.sh.
set -eu
[ $# -eq 2 ] || { sed -n '2,4p' "$0" >&2; exit 2; }
root=$(cd "$(dirname "$0")/../.." && pwd)
line=$(awk -F '\t' -v n="$1" '$1 == n' "$root/scripts/public_corpus/projects.tsv")
[ -n "$line" ] || { echo "no project $1 in projects.tsv" >&2; exit 2; }
repo=$(printf '%s' "$line" | cut -f2)
rev=$(printf '%s' "$line" | cut -f3)
expected=$(printf '%s' "$line" | cut -f4)
jdks=$(printf '%s' "$line" | cut -f5)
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
result=$(tail -1 "$dir/build/ktrs-public-corpus/report.txt")
[ "$result" = "RESULT: $expected" ] || { echo "$1: $result, expected RESULT: $expected" >&2; exit 1; }
echo "$1: $result"
