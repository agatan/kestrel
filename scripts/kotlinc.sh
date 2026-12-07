#!/bin/sh
# Runs a released kotlinc (kotlin-compiler-embeddable from the Gradle cache) on Kotlin/Java files,
# to check upstream behaviour of a reduced case without a Kotlin distribution:
#   scripts/kotlinc.sh 2.3.21 sample.kt Base.java
# The version must have been downloaded by some Gradle build (kotlin-compiler-embeddable and
# kotlin-stdlib of that version). Diagnostics go to stderr; class files to a temporary directory.
# KOTLINC_GRADLE_STYLE=1 renders diagnostics as Gradle does (`w: file:///path:line:col message`,
# the format of `kestrel check`).
set -eu
[ $# -ge 2 ] || { echo "usage: $0 <kotlin version> <files...>" >&2; exit 2; }
version=$1
shift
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

out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
renderer=
[ -n "${KOTLINC_GRADLE_STYLE:-}" ] && renderer=-Dorg.jetbrains.kotlin.cliMessageRenderer=GradleStyle
java $renderer -cp "$classpath" org.jetbrains.kotlin.cli.jvm.K2JVMCompiler -no-stdlib -no-reflect -classpath "$stdlib" -d "$out" "$@"
