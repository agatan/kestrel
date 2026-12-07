# ktrs

A Go reimplementation of the Kotlin K2 frontend (diagnostics only, no code generation) plus a
detekt/ktlint-compatible linter with type resolution and custom rules. kotlinc still builds the
artifacts; ktrs answers "does this change compile and lint cleanly?" in seconds, for the inner
loop (people and coding agents) and for CI.

- **Contract and current state:** [docs/STATUS.md](docs/STATUS.md)
- **Design:** [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- **Custom lint rules** (YAML patterns, JS/TS scripts, no build): [docs/CUSTOM_RULES.md](docs/CUSTOM_RULES.md),
  [docs/EXTENSIBILITY.md](docs/EXTENSIBILITY.md)
- **Working on ktrs itself:** [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md)
- **History of past passes:** [docs/HISTORY.md](docs/HISTORY.md)

Status in one line: shadow-run it next to your build first. On the public corpus its compiler
diagnostics match kotlinc's; it is not yet a replacement for `compileKotlin` as a merge gate
(see STATUS.md, "Verified Health Snapshot").

## What you get

| Command | What it does |
|---|---|
| `./gradlew ktrsCheck` | Gradle task of the `dev.ktrs` plugin: runs the source generators (KSP, ...), exports the project model to `build/ktrs/model.json`, runs `ktrs check` |
| `ktrs check [project-dir]` | Type check (kotlinc's diagnostics) and lint (your custom rules, plus the built-in detekt/ktlint rules you select; with type resolution) of an exported model. Re-checks after edits in 0.3-0.7 s on a large project. `--fix` writes auto-corrections, `--checkstyle` prints checkstyle XML, `--detekt-task NAME` lints only the named detekt tasks, `--base-ref origin/main` lets custom rules compare with a git revision ([CUSTOM_RULES.md](docs/CUSTOM_RULES.md#base-revision---base-ref-git-ref)), `--jdk-home DIR` picks the JDK; lint options below |
| `ktrs lint <paths...>` | Lint files without a Gradle project (custom rules plus the selected built-in rules, configured by detekt's default config unless `--config`). `--format text\|checkstyle`, `--auto-correct`, `--rules ktrs-rules.yml`, lint options below, `--detekt-version 1.23.8\|2.0.0-alpha.7` (default: the 2.0.0-alpha.6 defaults), `--base <dir>` (project directory), `--base-ref <git-ref>` (base revision for custom rules); unknown options and missing paths exit 2, `--` ends the options |

Exit codes: 0 clean, 1 findings (or stale baseline entries with `--fail-on-stale-baseline`),
2 ktrs could not give a verdict (internal error, missing build output, unchecked session, a
bad option). A ktrs failure is never a silent pass.

### Lint options (`ktrs check` and `ktrs lint`)

**Built-in rules are opt-in.** By default ktrs runs only your custom rules (`ktrs-rules.yml`,
`--rules`), typed ones included under `ktrs check`; detekt's and ktlint's rules run when you
select them, so ktrs can sit next to an existing detekt job without duplicating it:

```yaml
# ktrs.yml (project root; for ktrs lint: the --base directory)
builtinRules: [potential-bugs, style:MagicNumber]   # or: all | detekt | ktlint | true | false
failOnStaleBaseline: true
```

| Option | Meaning |
|---|---|
| `--builtin-rules LIST` | Built-in rules that run, over `builtinRules` of `ktrs.yml`: presets `all`, `detekt` (every detekt rule set), `ktlint` (the ktlint wrapper); rule sets (`potential-bugs`); rules as reports print them (`style:MagicNumber`); comma-separated; `none` for none. A name that matches nothing is an error. The selected rules still follow the detekt config (`active`, options) |
| `--custom-only` | Same as `--builtin-rules none` (overrides `ktrs.yml`) |
| `--detekt-config FILE` | (`ktrs check`) the detekt config of every linted task; it configures custom rules too (`active`, `autoCorrect`, `excludes`, options). `ktrs lint` takes `--config` |
| `--baseline FILE` | Findings the baseline lists are not reported. Reads ktrs's format and detekt's `baseline.xml`. For `ktrs check` it replaces the detekt tasks' baselines |
| `--write-baseline FILE` | Writes the run's findings (not `@Suppress`-ed ones, not those `--auto-correct`/`--fix` removed) to `FILE` and reports none of them: ktrs's format, or detekt's XML when `FILE` ends in `.xml`. Re-running with `--baseline FILE` reports nothing |
| `--fail-on-stale-baseline` | Every baseline entry that suppressed no finding is an error (`error: stale baseline entry: ...` on stderr, `staleBaseline` in `--format json`), and the run exits 1. Needs a baseline (exit 2 without one or when the file is missing). Meant for full runs: a run over part of the project leaves the other files' entries unused |

Without detekt tasks in the model (or without `detekt.yml`), `ktrs check` lints the compilations'
Kotlin sources with type resolution, with `detekt.yml` at the root as config when it exists and
`ktrs-rules.yml` at the root. With no rule at all `ktrs check` skips the lint; `ktrs lint` exits 2.

ktrs's baseline format is JSON with one finding per line, sorted, so diffs stay readable. An
entry is the rule, the file relative to the project and detekt's signature of the element (no
line numbers: edits elsewhere in the file keep it valid); `count` is how many findings it covers:

```json
{
  "ktrsBaseline": 1,
  "issues": [
    {"rule":"custom:NoSleep","file":"src/main/kotlin/com/example/Jobs.kt","signature":"Thread.sleep(10)","count":2}
  ]
}
```

```sh
ktrs check . --write-baseline ktrs-baseline.json        # snapshot today's findings
ktrs check . --baseline ktrs-baseline.json --fail-on-stale-baseline   # CI: new findings or stale entries fail
```

Supported platforms of the released binary: macOS ARM64, Linux x86_64 and Linux ARM64 (GNU).
Needs a JDK (`--jdk-home DIR`, else `JAVA_HOME`, else the system's default JDK: `/usr/libexec/java_home`
on macOS, `java` on `PATH` elsewhere); `ktrs check` exits 2 without one. `./gradlew ktrsCheck` passes
Gradle's own JVM when `JAVA_HOME` is unset.

## Quick start

### 1. Try it without editing the project (init script)

Build the plugin and the binary of a checkout, then apply the plugin to any Gradle project with an
init script (the project is not edited; this is what `scripts/public_corpus/run.sh` does):

```sh
# in the ktrs checkout (Gradle on PATH; no wrapper is included)
go build -o bin/ktrs ./cmd/ktrs
gradle -p gradle-plugin jar            # gradle-plugin/build/libs/ktrs-gradle-plugin-*.jar

cat > /tmp/ktrs-init.gradle <<'EOF'
initscript { dependencies { classpath files('/path/to/ktrs/gradle-plugin/build/libs/ktrs-gradle-plugin-<version>.jar') } }
rootProject { apply plugin: dev.ktrs.gradle.KtrsPlugin }
EOF

cd /path/to/your/project
./gradlew --init-script /tmp/ktrs-init.gradle ktrsModel      # only export the model
./gradlew --init-script /tmp/ktrs-init.gradle ktrsCheck -Pktrs.bin=/path/to/ktrs/bin/ktrs
/path/to/ktrs/bin/ktrs check .                               # re-check with the exported model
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
  root, files not linted), `detektTasks` (the detekt tasks to lint, as `--detekt-task`),
  `builtinRules` and `failOnStaleBaseline` (see "Lint options"). Custom rules: `ktrs-rules.yml` next to `detekt.yml`
  ([docs/CUSTOM_RULES.md](docs/CUSTOM_RULES.md)).
- **Lint.** Built-in rules run only when selected (`builtinRules`). ktrs lints every detekt task with type resolution, so typed rules a project's plain
  `detekt` task never ran can report existing violations. To lint what CI runs, select the tasks:
  `ktrs check --detekt-task detekt` (the plain tasks, without type resolution) or
  `--detekt-task detektMain,:app:detektTest` (names or paths), or `detektTasks` in `ktrs.yml`. detekt 1.x configs are read as detekt
  1.23.8. Rules shipped in detekt plugin jars (JVM) do not run; `ktrs check` warns about their
  active rules, and they can be ported as custom rules.
- **Incremental cache** (`build/ktrs/go-cache/`): output and exit code are byte-identical to an
  uncached run; a session is re-analyzed only when its sources or the declarations of a
  compilation it depends on change.
- **Configuration cache.** `ktrsModelPart`, `ktrsModel`, `ktrsCheck` and the skipping of compiled
  outputs are compatible; opt in with `org.gradle.configuration-cache=true` or
  `--configuration-cache`. The consumer's own build logic must be compatible too.

### Experimental headers

The `-Pktrs.experimentalHeaders` mode of the plugin needs a binary with the `headers` command, an
experiment of the former Rust implementation that the Go implementation does not have (see
STATUS.md, Non-Goals). Leave it off.

## Develop

ktrs is a single Go module: `go build -o bin/ktrs ./cmd/ktrs`, `go test ./...`, `go vet ./...`.
Go and JDK setup, test data, heavy-command rules and the conformance suite are in
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md). Plugin tests: `gradle -p gradle-plugin test`
(`KtrsHeadersTest` uses `bin/ktrs` or `-Pktrs.testBinary=...`, downloads the Kotlin
2.4.21 / KSP 2.3.12 / detekt Gradle plugins, and is skipped when the binary is missing). Local
plugin: `gradle -p gradle-plugin publishToMavenLocal` (default version 0.2.0; override with
`-Pversion=...`), then add `mavenLocal()` to the consumer's `pluginManagement` repositories and
set `ktrs { binary = "/path/to/ktrs/bin/ktrs" }`.

## License

Apache-2.0, see [LICENSE](LICENSE) and [NOTICE](NOTICE).
