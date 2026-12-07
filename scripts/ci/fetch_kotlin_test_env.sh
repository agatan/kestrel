#!/bin/sh
# Fetches the binaries of the Kotlin repository that upstream's diagnostic tests put on the
# classpath and that are not on Maven Central: the mock JDK (`TestJdkKind.MOCK_JDK`, the default of
# every test without `FULL_JDK` / `JDK_KIND`), its annotations jar
# (`KotlinStandardLibrariesPathProvider.getAnnotationsJar`, always on the classpath) and the
# modified mock JDK (`JDK_KIND: MODIFIED_MOCK_JDK`), and the sources of the foreign annotations of
# `ENABLE_FOREIGN_ANNOTATIONS` (compiled here with $JAVA_HOME). The binaries are reduced OpenJDK class
# files, so they are not vendored: this script copies them from the Kotlin checkout `KOTLIN_SRC` (default
# ~/repos/src/github.com/JetBrains/kotlin) or downloads them from raw.githubusercontent.com at the
# commit of third_party/kotlin/COMMIT, into
# ${KESTREL_KOTLIN_TEST_ENV:-~/.cache/kestrel/kotlin-test-env}/<commit>/<upstream path>, and fails unless
# every file has the SHA-256 recorded below. Idempotent. It also verifies the committed minimal
# stdlib of third_party/kotlin_test_env against its recorded hash.
#   scripts/ci/fetch_kotlin_test_env.sh            # fetch
#   scripts/ci/fetch_kotlin_test_env.sh --check    # only verify every file (hashes; built jars: one class per source)
# The conformance suites fail (they do not skip) when a file is missing.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
commit=$(tr -d '[:space:]' < "$root/third_party/kotlin/COMMIT")
dest=${KESTREL_KOTLIN_TEST_ENV:-$HOME/.cache/kestrel/kotlin-test-env}/$commit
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
23424d47c216adefca1321c74cb06bbd1881c6aa448159f03d296b67ff4f7f8d third-party/java8-annotations/org/checkerframework/checker/nullness/qual/NonNull.java
3df5f1c89a91a506357507e0c1e1818e4a83b7a269c95c4ac0208fbd82ca73e5 third-party/java8-annotations/org/checkerframework/checker/nullness/qual/Nullable.java
867156ba032fd5b1feac112e61719db5cb14a64da22b31aa0d6228ad1eb04849 third-party/java8-annotations/org/eclipse/jdt/annotation/NonNull.java
328ec83870835e8ec52ff7d8bbc7f03236e829dffaaa38f83d03b55a6082fe1b third-party/java8-annotations/org/eclipse/jdt/annotation/Nullable.java
82b1e777e80aeefc62bae20d64453c393f79a9933efb5177c3bf155ff887484c third-party/java8-annotations/org/jetbrains/annotations/NotNull.java
9a6af9325d0e6357ad2e246fa9ec671910190251c530262faf7d45de2707e417 third-party/java8-annotations/org/jetbrains/annotations/Nullable.java
3b0e0e9a47cdd2d7c03de733c2c94210d632634264739e07bd2978fd631c4eb5 third-party/java8-annotations/org/jspecify/annotations/NonNull.java
fc2896710c75b9c449860ba6bca850978ac3e79ffead55638d62ac5e692e6803 third-party/java8-annotations/org/jspecify/annotations/NullMarked.java
8ed198fa7b3baf7aa8f6a0eb2e41554d81636c0e75dd7949da313ec9001100e4 third-party/java8-annotations/org/jspecify/annotations/NullUnmarked.java
83255c3d7fa0f8bb44501b0b9cdc27a2fa2453e2df614d3be2789ca426ee4258 third-party/java8-annotations/org/jspecify/annotations/Nullable.java
1e797098c23a6f10dd521635973a58cc3d1637637849295901989cfe99c3880f third-party/java8-annotations/org/jspecify/annotations/NullnessUnspecified.java
89f6e954da393caf372599c62ef40aaaca708dca3d63223af74b75c7d8b87240 third-party/java8-annotations/org/jspecify/nullness/NullMarked.java
41af8cef2f0890603039bad2786c60133fce83e06735dcff564926fbf4b28124 third-party/java8-annotations/org/jspecify/nullness/Nullable.java
f725dc0dbe0208a7bc575b1c211dc01129e4e1e28d4dede2ff61367358b4f5c2 third-party/java8-annotations/org/jspecify/nullness/NullnessUnspecified.java
4807942043605b325f0fefa243344db0d11e32cebd8f133df2b7c5d8486f2312 third-party/jsr305/javax/annotation/CheckForNull.java
eb2d5ac7cd628dd3c59e5f7b14378fea531d5c76857df837cfe8f9a2ece1dddc third-party/jsr305/javax/annotation/Nonnull.java
511c9e8888bbdc13e0388eb5c3a882f43ff21160093b404c870ce94e83a1f509 third-party/jsr305/javax/annotation/Nullable.java
8945240e670935d851c87f94a0bdaa3a69cc940ccef2654fe500d913e2f07768 third-party/jsr305/javax/annotation/ParametersAreNonnullByDefault.java
828fffa618ac1cda2fc07fcc0e5e58785aadfe4bc481c0e4e8dc5fc23d662ce5 third-party/jsr305/javax/annotation/meta/TypeQualifier.java
27faa048d7c23bd6d79d3515816ec1f356758ae140c0edc702a74b91f9215395 third-party/jsr305/javax/annotation/meta/TypeQualifierDefault.java
309cf58e837f1bc63183fc9443b231904157f1ac25bfee0e5cebcae52f44eb51 third-party/jsr305/javax/annotation/meta/TypeQualifierNickname.java
4d1e2ca6f465ce130a8233086053acc991e5fd389f7e31c88a0cd19ef32c666a third-party/jsr305/javax/annotation/meta/TypeQualifierValidator.java
d79dfa99e03fa1eb6d0e6f024833ef16c1029b98975e2e767f760b2dbf4d8790 third-party/jsr305/javax/annotation/meta/When.java
FILES
# ENABLE_FOREIGN_ANNOTATIONS (JvmForeignAnnotationsConfigurator): the jsr305 sources compiled into
# a jar (createJsr305Jar), then the default ANNOTATIONS_PATH, third-party/java8-annotations,
# compiled against it (MockLibraryUtil.compileJavaFilesLibraryToJar). Built from the verified
# sources above when missing.
# verify_jar <jar> <source dir>: the jar is a readable zip with a class file for every source.
verify_jar() {
    entries=$(unzip -Z1 "$1" 2>/dev/null) || { echo "$1: not a readable jar" >&2; return 1; }
    for java in $(cd "$2" && find . -name '*.java' | sort); do
        class=${java#./}
        class=${class%.java}.class
        printf '%s\n' "$entries" | grep -qxF "$class" || { echo "$1: no $class" >&2; return 1; }
    done
}
compile_jar() { # <jar> <source dir> [classpath]
    jar=$1 dir=$2 cp=${3:-}
    if [ -f "$jar" ]; then
        if verify_jar "$jar" "$dir"; then
            return
        fi
        if [ "$check_only" = --check ]; then
            echo "corrupt: $jar (scripts/ci/fetch_kotlin_test_env.sh)" >&2
            exit 1
        fi
        echo "rebuilding $jar" >&2
        rm -f "$jar"
    fi
    if [ "$check_only" = --check ]; then
        echo "missing: $jar (scripts/ci/fetch_kotlin_test_env.sh)" >&2
        exit 1
    fi
    [ -n "${JAVA_HOME:-}" ] || { echo "JAVA_HOME must point at a JDK to compile $jar" >&2; exit 1; }
    classes=$(mktemp -d)
    # shellcheck disable=SC2046
    "$JAVA_HOME/bin/javac" -nowarn --release 8 ${cp:+-cp "$cp"} -d "$classes" $(find "$dir" -name '*.java' | sort)
    "$JAVA_HOME/bin/jar" cf "$jar.tmp" -C "$classes" .
    rm -r "$classes"
    verify_jar "$jar.tmp" "$dir" || { rm -f "$jar.tmp"; exit 1; }
    mv "$jar.tmp" "$jar"
    echo "built $jar"
}
compile_jar "$dest/third-party/jsr305.jar" "$dest/third-party/jsr305"
compile_jar "$dest/third-party/foreign-annotations-java8.jar" "$dest/third-party/java8-annotations" "$dest/third-party/jsr305.jar"
