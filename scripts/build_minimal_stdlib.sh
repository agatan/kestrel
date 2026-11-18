#!/bin/sh
# Builds upstream's `kotlin-stdlib-jvm-minimal-for-test` ("Kotlin Mock Runtime for Tests"), the
# stdlib the Kotlin compiler's diagnostic tests run against unless a test says `WITH_STDLIB`
# (`JvmEnvironmentConfigurator.getLibraryFilesExceptRealRuntime`, `ConfigurationKind.JDK_ONLY`).
# It is not published to Maven Central, so it is compiled here as
# `libraries/stdlib/jvm-minimal-for-test/build.gradle.kts` does: the listed stdlib sources at the
# commit of third_party/kotlin/COMMIT, the compiler arguments of that build file, kotlinc 2.4.21
# (kotlin-compiler-embeddable of the Gradle cache), plus the `.kotlin_builtins` of kotlin-stdlib.
#
#   scripts/build_minimal_stdlib.sh            # build, write third_party/kotlin_test_env/*.jar + .sha256
#   scripts/build_minimal_stdlib.sh --check    # build, fail unless identical to the committed jar
#
# Sources come from the Kotlin checkout `KOTLIN_SRC` (default ~/repos/src/github.com/JetBrains/kotlin,
# which must be at the pinned commit) or, when that directory does not exist, from
# raw.githubusercontent.com at the pinned commit. The jar is written with stored entries in sorted
# order and a fixed timestamp, so the same compiler output gives the same bytes.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
mode=${1:-}
commit=$(tr -d '[:space:]' < "$root/third_party/kotlin/COMMIT")
version=2.4.21
dest=$root/third_party/kotlin_test_env
jar_name=kotlin-stdlib-jvm-minimal-for-test-$version.jar
src=${KOTLIN_SRC:-$HOME/repos/src/github.com/JetBrains/kotlin}
cache=${GRADLE_USER_HOME:-$HOME/.gradle}/caches/modules-2/files-2.1

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# <upstream directory> <compilation: common|jvm> <files...>, as build.gradle.kts lists them.
S=libraries/stdlib
sources() {
    cat <<EOF
$S/src common kotlin/Annotation.kt kotlin/Any.kt kotlin/Array.kt kotlin/ArrayIntrinsics.kt kotlin/Arrays.kt kotlin/Boolean.kt kotlin/Char.kt kotlin/CharSequence.kt kotlin/Collections.kt kotlin/Comparable.kt kotlin/Enum.kt kotlin/Function.kt kotlin/Iterator.kt kotlin/Library.kt kotlin/Nothing.kt kotlin/Number.kt kotlin/Primitives.kt kotlin/String.kt kotlin/Throwable.kt kotlin/Unit.kt kotlin/util/Standard.kt kotlin/annotations/Multiplatform.kt kotlin/annotations/WasExperimental.kt kotlin/annotations/ReturnValue.kt kotlin/internal/Annotations.kt kotlin/internal/AnnotationsBuiltin.kt kotlin/concurrent/atomics/AtomicArrays.common.kt kotlin/concurrent/atomics/Atomics.common.kt kotlin/contextParameters/Context.kt kotlin/contextParameters/ContextOf.kt kotlin/contracts/ContractBuilder.kt kotlin/contracts/Effect.kt
$S/common/src common kotlin/ExceptionsH.kt
$S/jvm-minimal-for-test/common-src common minimalCollections.kt EnumEntries.kt Serializable.kt
$S/jvm/runtime jvm kotlin/NoWhenBranchMatchedException.kt kotlin/UninitializedPropertyAccessException.kt kotlin/TypeAliases.kt kotlin/text/TypeAliases.kt
$S/jvm/src jvm kotlin/ArrayIntrinsics.kt kotlin/Unit.kt kotlin/collections/TypeAliases.kt kotlin/enums/EnumEntriesJVM.kt kotlin/io/Serializable.kt
$S/jvm/builtins jvm Annotation.kt Any.kt Array.kt Arrays.kt AtomicArrays.kt Atomics.kt Boolean.kt Char.kt CharSequence.kt Collections.kt Comparable.kt Coroutines.kt Enum.kt Iterator.kt Library.kt Nothing.kt Number.kt Primitives.kt String.kt Throwable.kt
$S/jvm-minimal-for-test/jvm-src jvm minimalAtomics.kt minimalCollections.kt minimalThrowables.kt
EOF
}

if [ -d "$src/.git" ]; then
    head=$(git -C "$src" rev-parse HEAD)
    [ "$head" = "$commit" ] || { echo "$src is at $head, the pinned commit is $commit" >&2; exit 1; }
    # `jvm/builtins` is taken with `include("*.kt")`: the list above must be the directory.
    listed=$(sources | awk '$1 ~ /jvm\/builtins$/ { for (i = 3; i <= NF; i++) print $i }' | sort)
    present=$(cd "$src/$S/jvm/builtins" && ls *.kt | sort)
    [ "$listed" = "$present" ] || { echo "$S/jvm/builtins differs from the file list of $0" >&2; exit 1; }
fi

# The n-th source directory is copied to $work/<compilation>/<n>/ (file names may repeat).
n=0
sources | while read -r dir kind files; do
    n=$((n + 1))
    for f in $files; do
        out=$work/$kind/$n/$f
        mkdir -p "$(dirname "$out")"
        if [ -d "$src/.git" ]; then
            cp "$src/$dir/$f" "$out"
        else
            curl -fsSL --retry 3 -o "$out" "https://raw.githubusercontent.com/JetBrains/kotlin/$commit/$dir/$f"
        fi
    done
done

jar() { # group artifact version
    found=$(ls "$cache/$1/$2/$3"/*/"$2-$3.jar" 2>/dev/null | head -1)
    [ -n "$found" ] || { echo "$1:$2:$3 is not in $cache (scripts/ci/fetch_test_jars.sh)" >&2; exit 1; }
    printf '%s' "$found"
}
stdlib=$(jar org.jetbrains.kotlin kotlin-stdlib $version)
compiler=$(jar org.jetbrains.kotlin kotlin-compiler-embeddable $version)
compiler=$compiler:$stdlib
compiler=$compiler:$(jar org.jetbrains.kotlin kotlin-script-runtime $version)
compiler=$compiler:$(jar org.jetbrains.kotlin kotlin-reflect $version)
compiler=$compiler:$(jar org.jetbrains.kotlin kotlin-daemon-embeddable $version)
compiler=$compiler:$(jar org.jetbrains.kotlinx kotlinx-coroutines-core-jvm 1.10.2)
compiler=$compiler:$(jar org.jetbrains annotations 13.0)

cd "$work"
common=$(find common -name '*.kt' | LC_ALL=C sort | tr '\n' ',' | sed 's/,$//')
mkdir classes
# The compiler arguments of build.gradle.kts (`moduleName`, `freeCompilerArgs`, JDK 1.8 toolchain);
# commonMain's `compileOnly(project(":kotlin-stdlib"))` is the classpath.
# shellcheck disable=SC2046
java -cp "$compiler" org.jetbrains.kotlin.cli.jvm.K2JVMCompiler \
    -no-stdlib -no-reflect -classpath "$stdlib" -d classes -module-name kotlin-stdlib -jvm-target 1.8 \
    -Xmulti-platform "-Xcommon-sources=$common" \
    -Xallow-kotlin-package -Xexpect-actual-classes -Xmultifile-parts-inherit \
    -Xuse-14-inline-classes-mangling-scheme -Xno-new-java-annotation-targets -Xstdlib-compilation \
    -Xdont-warn-on-error-suppression -opt-in=kotlin.contracts.ExperimentalContracts \
    -opt-in=kotlin.ExperimentalMultiplatform -Xcontext-parameters -Xreturn-value-checker=full \
    -Xwarning-level=REDUNDANT_CLI_ARG:disabled \
    $(find common jvm -name '*.kt' | LC_ALL=C sort) 2> kotlinc.log || { cat kotlinc.log >&2; exit 1; }
if grep -q '^error:\|: error:' kotlinc.log; then
    cat kotlinc.log >&2
    exit 1
fi
# `jvmJar`: the `.kotlin_builtins` of kotlin-stdlib.
(cd classes && unzip -q -o "$stdlib" '*.kotlin_builtins')

python3 - "$work/classes" "$work/$jar_name" <<'EOF'
import os, sys, zipfile
classes, out = sys.argv[1], sys.argv[2]
names = sorted(
    os.path.relpath(os.path.join(d, f), classes)
    for d, _, files in os.walk(classes) for f in files
)
with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED) as jar:
    for name in names:
        info = zipfile.ZipInfo(name.replace(os.sep, "/"), date_time=(1980, 1, 1, 0, 0, 0))
        info.external_attr = 0o644 << 16
        with open(os.path.join(classes, name), "rb") as f:
            jar.writestr(info, f.read())
EOF
built=$(shasum -a 256 "$work/$jar_name" | cut -c1-64)

if [ "$mode" = --check ]; then
    expected=$(cut -c1-64 "$dest/$jar_name.sha256")
    committed=$(shasum -a 256 "$dest/$jar_name" | cut -c1-64)
    [ "$committed" = "$expected" ] || { echo "$dest/$jar_name: sha256 $committed, recorded $expected" >&2; exit 1; }
    [ "$built" = "$expected" ] || { echo "rebuilt jar: sha256 $built, committed $expected" >&2; exit 1; }
    echo "$jar_name: identical to the committed jar ($built)"
    exit 0
fi
mkdir -p "$dest"
cp "$work/$jar_name" "$dest/$jar_name"
printf '%s\n' "$built" > "$dest/$jar_name.sha256"
unzip -Z1 "$dest/$jar_name" > "$dest/$jar_name.entries"
echo "$dest/$jar_name: $built, $(wc -l < "$dest/$jar_name.entries" | tr -d ' ') entries"
