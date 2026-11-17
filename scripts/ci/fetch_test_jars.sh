#!/bin/sh
# Downloads the jars of scripts/ci/test_jars.txt from Maven Central into the Gradle cache layout
# the tests read, and fails when one cannot be fetched. Idempotent: present jars are kept.
#   scripts/ci/fetch_test_jars.sh            # fetch
#   scripts/ci/fetch_test_jars.sh --check    # only verify that every jar is present
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
cache=${GRADLE_USER_HOME:-$HOME/.gradle}/caches/modules-2/files-2.1
central=${MAVEN_CENTRAL:-https://repo.maven.apache.org/maven2}
check_only=${1:-}
missing=0
grep -v '^#' "$root/scripts/ci/test_jars.txt" | grep -v '^$' | while IFS=: read -r group artifact version; do
    dir=$cache/$group/$artifact/$version
    file=$artifact-$version.jar
    if ls "$dir"/*/"$file" >/dev/null 2>&1; then
        continue
    fi
    if [ "$check_only" = --check ]; then
        echo "missing: $group:$artifact:$version" >&2
        exit 1
    fi
    url=$central/$(echo "$group" | tr . /)/$artifact/$version/$file
    tmp=$(mktemp)
    curl -fsSL --retry 3 -o "$tmp" "$url"
    expected=$(curl -fsSL --retry 3 "$url.sha1" | cut -c1-40)
    actual=$(shasum -a 1 "$tmp" | cut -c1-40)
    [ "$expected" = "$actual" ] || { echo "$url: sha1 $actual, expected $expected" >&2; rm -f "$tmp"; exit 1; }
    mkdir -p "$dir/$actual"
    mv "$tmp" "$dir/$actual/$file"
    echo "fetched $group:$artifact:$version"
done
