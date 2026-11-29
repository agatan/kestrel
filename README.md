# ktrs

A Rust reimplementation of the Kotlin K2 frontend (diagnostics only, no code generation) plus a
detekt/ktlint-compatible linter with type resolution and custom rules. kotlinc still builds the
artifacts; ktrs answers "does this change compile and lint cleanly?" in seconds, for the inner
loop (people and coding agents) and for CI.

- **Contract and current state:** [docs/STATUS.md](docs/STATUS.md)
- **Design:** [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- **Custom lint rules** (YAML patterns, JS/TS scripts, no Rust build): [docs/CUSTOM_RULES.md](docs/CUSTOM_RULES.md),
  [docs/EXTENSIBILITY.md](docs/EXTENSIBILITY.md) (Rust rule sets)
- **Working on ktrs itself:** [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md)
- **History of past passes:** [docs/HISTORY.md](docs/HISTORY.md)

Status in one line: shadow-run it next to your build first. On the public corpus its compiler
diagnostics match kotlinc's; it is not yet a replacement for `compileKotlin` as a merge gate
(see STATUS.md, "Verified Health Snapshot").

## What you get

| Command | What it does |
|---|---|
| `./gradlew ktrsCheck` | Gradle task of the `dev.ktrs` plugin: runs the source generators (KSP, ...), exports the project model to `build/ktrs/model.json`, runs `ktrs check` |
| `ktrs check [project-dir]` | Type check (kotlinc's diagnostics) and lint (detekt + ktlint, with type resolution) of an exported model. Re-checks after edits in 0.3-0.7 s on a large project. `--fix` writes auto-corrections, `--checkstyle` prints checkstyle XML |
| `ktrs lint <paths...>` | Lint files without a Gradle project (detekt's default config unless `--config`). `--format text\|checkstyle`, `--auto-correct`, `--rules ktrs-rules.yml`, `--detekt-version 1.23.8` |
| `ktrs headers ...` | Experimental: JVM declaration headers (see ARCHITECTURE.md). Off by default |

Exit codes: 0 clean, 1 findings, 2 ktrs could not give a verdict (internal error, missing build
output, unchecked session). A ktrs failure is never a silent pass.

Supported platforms of the released binary: macOS ARM64, Linux x86_64 and Linux ARM64 (GNU).
Needs a JDK (`JAVA_HOME`, or `java` on `PATH`; the CLI reads `java.home`).

## Quick start

### 1. Try it without editing the project (init script)

Build the plugin and the binary of a checkout, then apply the plugin to any Gradle project with an
init script (the project is not edited; this is what `scripts/public_corpus/run.sh` does):

```sh
# in the ktrs checkout (Gradle on PATH; no wrapper is included)
scripts/heavy.sh cargo build --release -p ktrs
gradle -p gradle-plugin jar            # gradle-plugin/build/libs/ktrs-gradle-plugin-*.jar

cat > /tmp/ktrs-init.gradle <<'EOF'
initscript { dependencies { classpath files('/path/to/ktrs/gradle-plugin/build/libs/ktrs-gradle-plugin-<version>.jar') } }
rootProject { apply plugin: dev.ktrs.gradle.KtrsPlugin }
EOF

cd /path/to/your/project
./gradlew --init-script /tmp/ktrs-init.gradle ktrsModel      # only export the model
./gradlew --init-script /tmp/ktrs-init.gradle ktrsCheck -Pktrs.bin=/path/to/ktrs/target/release/ktrs
/path/to/ktrs/target/release/ktrs check .                    # re-check with the exported model
```

### 2. Add the Gradle plugin to a project

Releases (tags `v*`, built by `.github/workflows/release.yml`, run by hand on the tag) contain `ktrs-<target>.tar.gz`
(the `ktrs` executable only) and its `.sha256`, and publish the Gradle plugin to GitHub Packages
with the tag's version without `v`. Latest release: **v0.1.17**.

In **settings.gradle.kts** (keep `pluginManagement` first):

```kotlin
pluginManagement {
    repositories {
        maven {
            url = uri("https://maven.pkg.github.com/agatan/ktrs")
            credentials {
                username = providers.gradleProperty("gpr.user").orNull ?: System.getenv("GITHUB_ACTOR")
                password = providers.gradleProperty("gpr.key").orNull ?: System.getenv("GITHUB_TOKEN")
            }
        }
        gradlePluginPortal()
    }
}
```

In the root **build.gradle.kts**:

```kotlin
plugins { id("dev.ktrs") version "0.1.17" } // a published tag's version

// Optional: the binary version defaults to the plugin version, the repository to agatan/ktrs.
ktrs {
    version = "0.1.17"
    repository = "agatan/ktrs"
}
```

Credentials: set `gpr.user=<GitHub username>` and `gpr.key=<PAT>` in `~/.gradle/gradle.properties`,
or `GITHUB_ACTOR` and `GITHUB_TOKEN`. For GitHub Packages the PAT needs `read:packages` and access
to the repository; downloading release assets needs repository read access (classic PAT: `repo`;
fine-grained PAT: Contents read). Authorize organization SSO if required. Never commit tokens.
The binary downloader reads the Gradle property `ktrs.githubToken`, then `gpr.key`, then the
environment variable `GITHUB_TOKEN`; use `ktrs.githubToken` when release access needs a different
token from Maven package access.

### 3. Run it

```sh
./gradlew ktrsCheck                    # [-Pktrs.fix] [-Pktrs.skipGenerators]
./gradlew ktrsModel                    # only export build/ktrs/model.json
ktrs check <project-dir>               # re-check with the exported model (inner loop)
ktrs lint <paths...>                   # lint files without a project
```

`ktrsCheck` downloads the matching release through the GitHub REST API at execution time (needs
`tar` on `PATH`), verifies its SHA-256 and installs it atomically at
`<gradleUserHome>/caches/ktrs/<version>/<target>/ktrs`; an existing executable is reused (clear
that entry when switching repositories for the same version). Configuration and `ktrsModel`
never download. To use a local build or another binary set `ktrs { binary = "/path/to/ktrs" }`
or pass `-Pktrs.bin=/path/to/ktrs` (highest priority; it bypasses platform detection and
downloading; `binary = "ktrs"` searches `PATH`). Unsupported platforms get an error with these
instructions.

## How the Gradle task behaves

- **Generators.** `ktrsCheck` runs the source generators first (KSP and other build dependencies
  of the compile tasks' sources) and the tasks that produce classpath artifacts that are not
  compilation outputs (shadow jars, jars of generated classes). They run when their inputs
  changed and read classes already on disk: compilations, jars and resource copies that already
  have an output are disabled in ktrs builds. KSP needs compiled dependencies, so without a
  build cache hit the KSP step compiles the modules it depends on; this dominates the end-to-end
  time. `-Pktrs.skipGenerators` runs none of it. The `ktrs` CLI itself never starts Gradle.
- **Project settings.** `<project>/ktrs.yml` holds ktrs-only settings in detekt config format
  (rules on/off, parameters; overrides the detekt config) plus `excludes` (globs relative to the
  root, files not linted). Custom rules: `ktrs-rules.yml` next to `detekt.yml`
  ([docs/CUSTOM_RULES.md](docs/CUSTOM_RULES.md)).
- **Lint.** ktrs lints every detekt task with type resolution, so typed rules a project's plain
  `detekt` task never ran can report existing violations. detekt 1.x configs are read as detekt
  1.23.8. Rules shipped in detekt plugin jars (JVM) do not run; `ktrs check` warns about their
  active rules, and they can be ported as custom rules.
- **Incremental cache** (`build/ktrs/cache/`): output and exit code are byte-identical to an
  uncached run; a session is re-analyzed only when its sources or the declarations of a
  compilation it depends on change.
- **Configuration cache.** `ktrsModelPart`, `ktrsModel`, `ktrsCheck` and the skipping of compiled
  outputs are compatible; opt in with `org.gradle.configuration-cache=true` or
  `--configuration-cache`. The consumer's own build logic must be compatible too.

### Experimental headers (off by default)

```sh
./gradlew ktrsCheck -Pktrs.experimentalHeaders=true   # or ktrs { experimentalHeaders = true }
```

Needs a binary with the `headers` command (set `ktrs { binary = ... }` until a release has it).
Kotlin JVM compilations without handwritten Java get `ktrsHeaders<compileTask>` tasks, and KSP2
tasks read those header directories instead of compiled classes, so upstream `compileKotlin` does
not run. Limits: only `ktrsCheck` requested by its full name enables it; sources with handwritten
Java, KSP1 and Android are not handled; unsupported compiler options or plugins fail the header
task; it is not configuration-cache compatible. No further investment until shadow-run data asks
for it (STATUS.md, Non-Goals).

## Develop

Rust toolchain, JDK and test-data setup, heavy-command rules and the conformance runners are in
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md). Plugin tests: `gradle -p gradle-plugin test`
(`KtrsHeadersTest` uses `target/release/ktrs` or `-Pktrs.testBinary=...`, downloads the Kotlin
2.4.21 / KSP 2.3.12 / detekt Gradle plugins, and is skipped when the binary is missing). Local
plugin: `gradle -p gradle-plugin publishToMavenLocal` (default version 0.1.0; override with
`-Pversion=...`), then add `mavenLocal()` to the consumer's `pluginManagement` repositories and
set `ktrs { binary = "/path/to/ktrs/target/release/ktrs" }`.

## License

Apache-2.0, see [LICENSE](LICENSE) and [NOTICE](NOTICE).
