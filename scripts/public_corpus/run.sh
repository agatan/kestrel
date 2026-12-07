#!/bin/sh
# Compares `kestrel check` with kotlinc on a checkout of a public JVM Gradle Kotlin project
# (contract property C1, see docs/STATUS.md and scripts/public_corpus/README.md):
#   scripts/public_corpus/run.sh <project-dir> [<out-dir>]
# Nothing in the project is edited: the `dev.kestrel` plugin of this checkout's gradle-plugin/ is
# applied by an init script. Steps (STEPS="model kotlinc detekt kestrel diff" by default; a rerun
# after a kestrel fix needs only STEPS="kestrel diff"):
#   model    build the plugin jar, `gradlew kestrelModel` (exports build/kestrel/model.json and builds
#            the classpath artifacts the model needs)
#   kotlinc  every compile task of the model with `--rerun-tasks --continue`: kotlinc's e:/w: lines
#   detekt   every detekt task of the model with `--continue` and XML reports: detekt's findings
#   kestrel     `kestrel check` (bin/kestrel, under scripts/heavy.sh) on the exported model
#   diff     diagnostics of both sides by file:line:col, severity and message (diff.py), and lint
#            findings by file:line:col and rule when the detekt step ran (lint_diff.py)
# Outputs in <out-dir> (default <project-dir>/build/kestrel-public-corpus): init.gradle, model.log,
# kotlinc.log, detekt.log, kestrel.out, kestrel.err, report.txt, lint_report.txt. Exit status 1 when the diagnostics differ.
# KESTREL_BIN=<binary> checks with another kestrel; KESTREL_GRADLE=<gradle> builds the plugin with another
# Gradle (default: the newest distribution under ~/.gradle/wrapper/dists). GRADLE_ARGS are added to
# both gradlew runs, e.g. GRADLE_ARGS=-Porg.gradle.java.installations.paths=<jdk17 home> for a
# project whose toolchain is not the JDK Gradle runs on.
set -eu
[ $# -ge 1 ] || { sed -n '2,4p' "$0" >&2; exit 2; }
project=$(cd "$1" && pwd)
root=$(cd "$(dirname "$0")/../.." && pwd)
out=${2:-$project/build/kestrel-public-corpus}
mkdir -p "$out"
out=$(cd "$out" && pwd)
steps=${STEPS:-model kotlinc detekt kestrel diff}
kestrel=${KESTREL_BIN:-$root/bin/kestrel}
model=$project/build/kestrel/model.json
[ -x "$project/gradlew" ] || { echo "$project has no gradlew" >&2; exit 2; }

has_step() { case " $steps " in *" $1 "*) return 0 ;; *) return 1 ;; esac; }

if has_step model; then
    gradle=${KESTREL_GRADLE:-$(ls -d "${GRADLE_USER_HOME:-$HOME/.gradle}"/wrapper/dists/gradle-*-bin/*/gradle-*/bin/gradle 2>/dev/null | sort -V | tail -1)}
    [ -n "$gradle" ] && [ -x "$gradle" ] || { echo "no Gradle distribution found; set KESTREL_GRADLE" >&2; exit 2; }
    "$gradle" -q -p "$root/gradle-plugin" jar
    jar=$(ls "$root"/gradle-plugin/build/libs/kestrel-gradle-plugin-*.jar)
    [ "$(printf '%s\n' "$jar" | wc -l)" -eq 1 ] || { echo "expected one plugin jar, found: $jar" >&2; exit 2; }
    cat > "$out/init.gradle" <<EOF
initscript { dependencies { classpath files('$jar') } }
rootProject { apply plugin: dev.kestrel.gradle.KestrelPlugin }
EOF
    rm -f "$model"
    echo "model: $project" >&2
    (cd "$project" && ./gradlew --console=plain ${GRADLE_ARGS:-} --init-script "$out/init.gradle" kestrelModel) > "$out/model.log" 2>&1 ||
        { tail -30 "$out/model.log" >&2; echo "kestrelModel failed, see $out/model.log" >&2; exit 2; }
fi
[ -f "$model" ] || { echo "no model at $model (run the model step)" >&2; exit 2; }

if has_step kotlinc; then
    tasks=$(python3 -I -c 'import json,sys
for c in json.load(open(sys.argv[1]))["compilations"]:
    print((c["project"].rstrip(":") + ":" + c["task"]))' "$model" | sort -u)
    echo "kotlinc: $(printf '%s\n' "$tasks" | wc -l | tr -d ' ') compile tasks" >&2
    set +e
    # shellcheck disable=SC2086 # one word per task path and argument
    (cd "$project" && ./gradlew --console=plain ${GRADLE_ARGS:-} --rerun-tasks --continue $tasks) > "$out/kotlinc.log" 2>&1
    echo "exit $?" > "$out/kotlinc.rc"
    set -e
    printf '%s\n' "$tasks" > "$out/kotlinc.tasks"
fi

if has_step detekt; then
    tasks=$(python3 -I -c 'import json,sys
for t in json.load(open(sys.argv[1])).get("detekt", []):
    print((t["project"].rstrip(":") + ":" + t["task"]))' "$model" | sort -u)
    if [ -n "$tasks" ]; then
        echo "detekt: $(printf '%s\n' "$tasks" | wc -l | tr -d ' ') tasks" >&2
        set +e
        # shellcheck disable=SC2086 # one word per task path and argument
        (cd "$project" && ./gradlew --console=plain ${GRADLE_ARGS:-} --init-script "$root/scripts/public_corpus/detekt-reports.gradle" -Pkestrel.detektReports="$out/detekt-reports.tsv" --no-configuration-cache --continue $tasks) > "$out/detekt.log" 2>&1
        echo "exit $?" > "$out/detekt.rc"
        set -e
    else
        rm -f "$out/detekt.rc"
    fi
fi

if has_step kestrel; then
    [ -x "$kestrel" ] || { echo "no kestrel binary at $kestrel (go build -o bin/kestrel ./cmd/kestrel)" >&2; exit 2; }
    echo "kestrel: $kestrel check $project --builtin-rules all" >&2
    set +e
    "$root/scripts/heavy.sh" "$kestrel" check "$project" --builtin-rules all > "$out/kestrel.out" 2> "$out/kestrel.err"
    echo "exit $?" > "$out/kestrel.rc"
    set -e
fi

if has_step diff; then
    if [ -f "$out/detekt.rc" ]; then
        python3 -I "$root/scripts/public_corpus/lint_diff.py" "$out" "$project" > "$out/lint_report.txt"
        cat "$out/lint_report.txt"
    fi
    python3 -I "$root/scripts/public_corpus/diff.py" "$out" "$project" > "$out/report.txt"
    cat "$out/report.txt"
    [ "$(tail -1 "$out/report.txt")" = "RESULT: identical" ]
fi
