#!/bin/sh
# Compiles the dependency modules of the multi-module tests of the Go checker suite with kotlinc
# (scripts/kotlinc-raw.sh, the version of internal/conformance/binarymodules.go) and javac into
# ${KESTREL_KOTLIN_TEST_ENV:-~/.cache/kestrel/kotlin-test-env}/<commit>/modules/<key>/: kotlinc's
# runner of these tests depends on modules in binary form. Idempotent (keyed by the module's
# sources, compiler arguments and classpath). Needs JAVA_HOME and the kotlin-compiler-embeddable
# jar in the Gradle cache.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
KESTREL_CONFORMANCE_BUILD_MODULES=1 exec go test ./internal/conformance -run '^TestBuildBinaryModules$' -count=1 -timeout 7200s -v "$@"
