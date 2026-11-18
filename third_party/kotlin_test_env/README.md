# Kotlin test environment

`kotlin-stdlib-jvm-minimal-for-test-2.4.21.jar` is upstream's "Kotlin Mock Runtime for Tests"
(`libraries/stdlib/jvm-minimal-for-test` of https://github.com/JetBrains/kotlin), the stdlib the
compiler's diagnostic tests are compiled against unless a test says `WITH_STDLIB`. JetBrains does
not publish it to Maven Central, so it is built here by `scripts/build_minimal_stdlib.sh`: the
stdlib sources that module's `build.gradle.kts` lists, at the commit of `third_party/kotlin/COMMIT`
(tag `v2.4.21`), compiled by kotlinc 2.4.21 with that build file's compiler arguments, plus the
`.kotlin_builtins` of kotlin-stdlib 2.4.21. The jar is written deterministically (stored entries,
sorted, fixed timestamp); `scripts/build_minimal_stdlib.sh --check` rebuilds it and fails unless
the result has the SHA-256 of `*.sha256`. `*.entries` lists its entries.

It is committed because it is small (170 kB), derived only from Apache-2.0 sources of the Kotlin
repository (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors;
licence and notice as `third_party/kotlin/LICENSE.txt` and `NOTICE.txt`), and the conformance
suites need it on every machine. Do not edit it by hand.

The other binaries of upstream's test environment, the mock JDK jars, are reduced OpenJDK class
files and are not committed: `scripts/ci/fetch_kotlin_test_env.sh` fetches them by hash.
