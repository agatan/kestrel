#!/bin/sh
# Generates the kotlinc expectations of the everyday-error corpus
# (crates/ktrs_resolve/tests/everyday, see its README.md):
#   scripts/everyday_expectations.sh [kotlin version] [case filter]
# Compiles every case with the released kotlinc of that version (default: the baseline 2.4.21;
# kotlin-compiler-embeddable and kotlin-stdlib from the Gradle cache, as scripts/kotlinc.sh) in
# one JVM and writes `<case>.txt` (baseline) or, for another version, `<case>.<version>.txt`
# where the output differs from the baseline. The filter is a substring of `<kind>/<name>`.
# Exit status 1 when kotlinc rejects a case under `valid/` or accepts another one.
# EVERYDAY_ROOT=<dir> names another corpus root and EVERYDAY_CLASSIFY=1 accepts cases of unknown
# validity (both for scripts/mutants.sh).
set -eu
baseline=2.4.21
version=${1:-$baseline}
filter=${2:-}
root=$(cd "$(dirname "$0")/.." && pwd)
cache=${GRADLE_USER_HOME:-$HOME/.gradle}/caches/modules-2/files-2.1

jar() { # group artifact [version]
    found=$(find "$cache/$1/$2${3:+/$3}" -name "$2-*.jar" ! -name '*-sources.jar' 2>/dev/null | sort | tail -1)
    [ -n "$found" ] || { echo "$1:$2${3:+:$3} is not in $cache" >&2; exit 1; }
    printf '%s' "$found"
}

stdlib=$(jar org.jetbrains.kotlin kotlin-stdlib "$version")
classpath=$(jar org.jetbrains.kotlin kotlin-compiler-embeddable "$version"):$stdlib
classpath=$classpath:$(jar org.jetbrains.kotlin kotlin-script-runtime "$version")
classpath=$classpath:$(jar org.jetbrains.kotlin kotlin-reflect "$version")
classpath=$classpath:$(jar org.jetbrains.kotlin kotlin-daemon-embeddable "$version")
classpath=$classpath:$(jar org.jetbrains.kotlinx kotlinx-coroutines-core-jvm)
classpath=$classpath:$(jar org.jetbrains annotations)
classes=$(mktemp -d)
trap 'rm -rf "$classes"' EXIT
javac -d "$classes" -cp "$classpath" "$root/scripts/everyday/EverydayKotlinc.java"
java -Xss8m -Xmx2g ${EVERYDAY_CLASSIFY:+-Deveryday.classify=true} -cp "$classpath:$classes" EverydayKotlinc "${EVERYDAY_ROOT:-$root/crates/ktrs_resolve/tests/everyday}" "$stdlib" "$version" "$baseline" "$filter"
