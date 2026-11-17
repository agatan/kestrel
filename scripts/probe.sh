#!/bin/sh
# Compares ktrs with a released kotlinc on loose Kotlin/Java files (one module, kotlin-stdlib):
#   scripts/probe.sh 2.4.21 a.kt B.java
# Prints both outputs normalized to `<severity>: <file>:<line>:<col> <message>` and their diff.
# Exit status 0 when they are identical. Build first:
#   scripts/heavy.sh cargo build --profile iter -p ktrs_resolve --example probe
# KTRS_PROBE_BIN overrides the probe binary (default: the iter build, else the release build).
set -eu
[ $# -ge 2 ] || { echo "usage: $0 <kotlin version> <files...>" >&2; exit 2; }
root=$(cd "$(dirname "$0")/.." && pwd)
version=$1
shift
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# kotlinc.sh's own failure would be swallowed below (kotlinc exits 1 on a compile error too).
cache=${GRADLE_USER_HOME:-$HOME/.gradle}/caches/modules-2/files-2.1/org.jetbrains.kotlin
for artifact in kotlin-compiler-embeddable kotlin-stdlib; do
    [ -d "$cache/$artifact/$version" ] || { echo "$artifact $version is not in the Gradle cache" >&2; exit 2; }
done
probe=${KTRS_PROBE_BIN:-$root/target/iter/examples/probe}
[ -x "$probe" ] || probe=$root/target/release/examples/probe
[ -x "$probe" ] || { echo "probe binary not built (see the header of $0)" >&2; exit 2; }
KTRS_PROBE_COMPILER_VERSION="$version" "$probe" "$@" > "$tmp/ktrs.raw"
sort "$tmp/ktrs.raw" > "$tmp/ktrs"
# kotlinc prints `w: file:///abs/path:line:col message`; multi-line messages keep their first line.
KOTLINC_GRADLE_STYLE=1 "$root/scripts/kotlinc.sh" "$version" "$@" 2>&1 | grep -E '^[ew]: ' | sed -E "s#file://$(pwd)/##; s#file://##" | sort > "$tmp/kotlinc" || true
echo "--- kotlinc $version"
cat "$tmp/kotlinc"
echo "--- ktrs"
grep -E '^[ew]: ' "$tmp/ktrs" > "$tmp/ktrs1" || true
cat "$tmp/ktrs1"
echo "--- diff (< kotlinc, > ktrs)"
diff "$tmp/kotlinc" "$tmp/ktrs1" && echo "identical"
