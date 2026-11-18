#!/bin/sh
# Fetches the binaries of the Kotlin repository that upstream's diagnostic tests put on the
# classpath and that are not on Maven Central: the mock JDK (`TestJdkKind.MOCK_JDK`, the default of
# every test without `FULL_JDK` / `JDK_KIND`), its annotations jar
# (`KotlinStandardLibrariesPathProvider.getAnnotationsJar`, always on the classpath) and the
# modified mock JDK (`JDK_KIND: MODIFIED_MOCK_JDK`). They are reduced OpenJDK class files, so they
# are not vendored: this script copies them from the Kotlin checkout `KOTLIN_SRC` (default
# ~/repos/src/github.com/JetBrains/kotlin) or downloads them from raw.githubusercontent.com at the
# commit of third_party/kotlin/COMMIT, into
# ${KTRS_KOTLIN_TEST_ENV:-~/.cache/ktrs/kotlin-test-env}/<commit>/<upstream path>, and fails unless
# every file has the SHA-256 recorded below. Idempotent. It also verifies the committed minimal
# stdlib of third_party/kotlin_test_env against its recorded hash.
#   scripts/ci/fetch_kotlin_test_env.sh            # fetch
#   scripts/ci/fetch_kotlin_test_env.sh --check    # only verify that every file is present
# The conformance suites fail (they do not skip) when a file is missing.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
commit=$(tr -d '[:space:]' < "$root/third_party/kotlin/COMMIT")
dest=${KTRS_KOTLIN_TEST_ENV:-$HOME/.cache/ktrs/kotlin-test-env}/$commit
src=${KOTLIN_SRC:-$HOME/repos/src/github.com/JetBrains/kotlin}
check_only=${1:-}
sha() { shasum -a 256 "$1" | cut -c1-64; }
# The committed minimal stdlib (scripts/build_minimal_stdlib.sh) must be the recorded build.
minimal=$(ls "$root"/third_party/kotlin_test_env/kotlin-stdlib-jvm-minimal-for-test-*.jar)
[ "$(sha "$minimal")" = "$(cut -c1-64 "$minimal.sha256")" ] || { echo "$minimal does not have the SHA-256 of $minimal.sha256" >&2; exit 1; }
while read -r expected path; do
    file=$dest/$path
    if [ -f "$file" ] && [ "$(sha "$file")" = "$expected" ]; then
        continue
    fi
    if [ "$check_only" = --check ]; then
        echo "missing or wrong hash: $file (scripts/ci/fetch_kotlin_test_env.sh)" >&2
        exit 1
    fi
    tmp=$(mktemp)
    if [ -f "$src/$path" ] && [ "$(sha "$src/$path")" = "$expected" ]; then
        cp "$src/$path" "$tmp"
    else
        curl -fsSL --retry 3 -o "$tmp" "https://raw.githubusercontent.com/JetBrains/kotlin/$commit/$path"
    fi
    actual=$(sha "$tmp")
    [ "$actual" = "$expected" ] || { echo "$path: sha256 $actual, expected $expected" >&2; rm -f "$tmp"; exit 1; }
    mkdir -p "$(dirname "$file")"
    mv "$tmp" "$file"
    echo "fetched $path"
done <<'FILES'
05636720ba2cdc0c90b3c0c30cd9dda0822b3a2957cf433ecd07827f562cbbf6 third-party/mockJDKs/mockJDK/jre/lib/rt.jar
4646c0b90214ba3a69859633f0358d98e42be6675219b0378281b578ed9d65c0 third-party/mockJDKs/mockJDK/jre/lib/annotations.jar
580524c82115fa5733c6e06db9b0ed327f4bc9ba2beb533d711dd9453014eaff third-party/mockJDKs/mockJDKModified/rt.jar
FILES
