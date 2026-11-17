# Public corpus

Open-source JVM Gradle Kotlin projects on which `ktrs check` must report what kotlinc reports:
no false error and no extra or missing warning (contract property C1 of `docs/STATUS.md`).

```sh
scripts/heavy.sh cargo build --release -p ktrs
scripts/public_corpus/run.sh ~/repos/src/github.com/<owner>/<repo>    # logs in <repo>/build/ktrs-public-corpus
STEPS="ktrs diff" scripts/public_corpus/run.sh <checkout>              # after a ktrs fix: kotlinc's log is reused
```

`run.sh` applies the `dev.ktrs` plugin of this checkout through an init script (the project is not
edited), exports the model with `gradlew ktrsModel`, runs every compile task of the model with
`--rerun-tasks --continue` (kotlinc's `e:`/`w:` lines are the oracle), runs
`target/release/ktrs check` under `scripts/heavy.sh`, and diffs the diagnostics by
`file:line:col`, severity and the first line of the message (`diff.py`). It exits 1 when they
differ. `report.txt` ends with `RESULT: identical`, `same diagnostics, other messages` (a text that
changed between kotlinc releases), `different`, or `untrustworthy run`: a compile task did not
run, the build failed without a Kotlin error, a compilation was not exported, or ktrs did not
check every session.

Needs JDK 21 on `JAVA_HOME`, network for the first Gradle run, and a Gradle distribution under
`~/.gradle/wrapper/dists` to build the plugin jar (or `KTRS_GRADLE=<gradle>`).

## Projects

Measured revisions and results (kotlinc of the project's own Kotlin Gradle plugin; ktrs takes
the language version from it but prints the texts of kotlinc 2.4.21, so on an older Kotlin
compare a reduced case with `scripts/probe.sh <version>` before treating a difference as a bug).

| Project | Revision | Kotlin | Compilations / files | kotlinc | ktrs |
|---|---|---|---|---|---|
| [detekt/detekt](https://github.com/detekt/detekt) | `bc658da` | 2.4.21 | 69 / 1,001 | 0 errors, 0 warnings | identical |
| [JetBrains/Exposed](https://github.com/JetBrains/Exposed) | `51b78c1fa` | 2.3.20 | 52 / 708 | 0 errors, 516 warnings | 0 errors; 498 warnings identical, 8 at the same position with the 2.4.21 text, 10 missed (`PLATFORM_CLASS_MAPPED_TO_KOTLIN` on the inferred type argument of a Java generic method) |
| [square/moshi](https://github.com/square/moshi) | `889013ec` | 2.3.21 | 17 / 161 | 0 errors, 4 warnings | identical |

Exposed needs a JDK 17 toolchain, which Gradle does not find under Homebrew by itself:
`GRADLE_ARGS=-Porg.gradle.java.installations.paths=/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home`.
