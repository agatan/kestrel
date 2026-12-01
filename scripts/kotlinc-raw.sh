#!/bin/sh
# Runs a released kotlinc (kotlin-compiler-embeddable from the Gradle cache) with exactly the
# given compiler arguments (no classpath, stdlib or output directory added, unlike kotlinc.sh):
#   scripts/kotlinc-raw.sh 2.4.21 -no-stdlib -no-jdk -classpath a.jar -d out a.kt
# The conformance harness compiles the dependency modules of multi-module tests with it.
set -eu
[ $# -ge 2 ] || { echo "usage: $0 <kotlin version> <compiler arguments...>" >&2; exit 2; }
version=$1
shift
cache=${GRADLE_USER_HOME:-$HOME/.gradle}/caches/modules-2/files-2.1

jar() { # group artifact [version]
    found=$(find "$cache/$1/$2${3:+/$3}" -name "$2-*.jar" ! -name '*-sources.jar' 2>/dev/null | sort | tail -1)
    # Not 1: that is kotlinc's exit code for compilation errors.
    [ -n "$found" ] || { echo "$1:$2${3:+:$3} is not in $cache" >&2; exit 125; }
    printf '%s' "$found"
}

classpath=$(jar org.jetbrains.kotlin kotlin-compiler-embeddable "$version")
classpath=$classpath:$(jar org.jetbrains.kotlin kotlin-stdlib "$version")
classpath=$classpath:$(jar org.jetbrains.kotlin kotlin-script-runtime "$version")
classpath=$classpath:$(jar org.jetbrains.kotlin kotlin-reflect "$version")
classpath=$classpath:$(jar org.jetbrains.kotlin kotlin-daemon-embeddable "$version")
classpath=$classpath:$(jar org.jetbrains.kotlinx kotlinx-coroutines-core-jvm)
classpath=$classpath:$(jar org.jetbrains annotations)
exec "${JAVA_HOME:+$JAVA_HOME/bin/}java" -cp "$classpath" org.jetbrains.kotlin.cli.jvm.K2JVMCompiler "$@"
