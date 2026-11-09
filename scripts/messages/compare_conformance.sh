#!/bin/sh
# Compares the diagnostic messages of ktrs with those of a released kotlinc over the cases of the
# checker conformance suite (single-module cases of compiler/testData/diagnostics):
#   scripts/messages/compare_conformance.sh 2.4.21 <work dir> [--mismatches]
# The checker runner writes every case and the ktrs messages to <work dir>; kotlinc then compiles
# each case in one JVM; scripts/messages/compare_messages.py compares the messages at the
# positions both report. KTRS_CONFORMANCE_FILTER restricts the cases. With KEEP_KOTLINC=1 the
# kotlinc output of an earlier run in <work dir> is kept (only ktrs is run again; kotlinc only
# for cases without output).
set -eu
[ $# -ge 2 ] || { echo "usage: $0 <kotlin version> <work dir> [--mismatches]" >&2; exit 2; }
version=$1
work=$2
shift 2
root=$(cd "$(dirname "$0")/../.." && pwd)
cache=${GRADLE_USER_HOME:-$HOME/.gradle}/caches/modules-2/files-2.1

jar() { # group artifact [version]
    found=$(find "$cache/$1/$2${3:+/$3}" -name "$2-*.jar" ! -name '*-sources.jar' 2>/dev/null | sort | tail -1)
    [ -n "$found" ] || { echo "$1:$2${3:+:$3} is not in $cache" >&2; exit 1; }
    printf '%s' "$found"
}

if [ -n "${KEEP_KOTLINC:-}" ]; then
    find "$work" -name ktrs.txt -delete
else
    rm -rf "$work"
fi
mkdir -p "$work"
KTRS_CONFORMANCE_MESSAGES_DIR=$work "$root/scripts/heavy.sh" cargo test --release -p ktrs_resolve --test conformance_checkers -- --ignored --nocapture > "$work.ktrs.log" 2>&1

stdlib=$(jar org.jetbrains.kotlin kotlin-stdlib "$version")
classpath=$(jar org.jetbrains.kotlin kotlin-compiler-embeddable "$version"):$stdlib
classpath=$classpath:$(jar org.jetbrains.kotlin kotlin-script-runtime "$version")
classpath=$classpath:$(jar org.jetbrains.kotlin kotlin-reflect "$version")
classpath=$classpath:$(jar org.jetbrains.kotlin kotlin-daemon-embeddable "$version")
classpath=$classpath:$(jar org.jetbrains.kotlinx kotlinx-coroutines-core-jvm)
classpath=$classpath:$(jar org.jetbrains annotations)
classes=$(mktemp -d)
trap 'rm -rf "$classes"' EXIT
javac -d "$classes" -cp "$classpath" "$root/scripts/messages/BatchKotlinc.java"
for dir in "$work"/*/; do [ -e "$dir/kotlinc.txt" ] || printf '%s\n' "$dir"; done | xargs -n 200 "$root/scripts/heavy.sh" java -Xss8m -cp "$classpath:$classes" BatchKotlinc "$stdlib" > "$work.kotlinc.log" 2>&1
python3 "$root/scripts/messages/compare_messages.py" "$work" "$@"
