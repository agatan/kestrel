#!/bin/sh
# Regenerates crates/ktrs_resolve/src/checkers/message_table.rs from a released kotlinc (the
# kotlin-compiler-embeddable jar of the Gradle cache, as scripts/kotlinc.sh):
#   scripts/gen_message_table.sh 2.4.21
set -eu
[ $# -eq 1 ] || { echo "usage: $0 <kotlin version>" >&2; exit 2; }
version=$1
root=$(cd "$(dirname "$0")/.." && pwd)
cache=${GRADLE_USER_HOME:-$HOME/.gradle}/caches/modules-2/files-2.1

jar() { # group artifact [version]
    found=$(find "$cache/$1/$2${3:+/$3}" -name "$2-*.jar" ! -name '*-sources.jar' 2>/dev/null | sort | tail -1)
    [ -n "$found" ] || { echo "$1:$2${3:+:$3} is not in $cache" >&2; exit 1; }
    printf '%s' "$found"
}

classpath=$(jar org.jetbrains.kotlin kotlin-compiler-embeddable "$version"):$(jar org.jetbrains.kotlin kotlin-stdlib "$version")
classpath=$classpath:$(jar org.jetbrains.kotlinx kotlinx-coroutines-core-jvm)
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
javac -d "$out" -cp "$classpath" "$root/scripts/messages/DumpMessages.java"
java -cp "$classpath:$out" DumpMessages "$version" > "$out/message_table.rs"
mv "$out/message_table.rs" "$root/crates/ktrs_resolve/src/checkers/message_table.rs"
