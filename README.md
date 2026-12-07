# kestrel

A Go reimplementation of the Kotlin K2 frontend (diagnostics only, no code generation) plus a
detekt/ktlint-compatible linter with type resolution and custom rules. kotlinc still builds the
artifacts; kestrel answers "does this change compile and lint cleanly?" in seconds, for the inner
loop (people and coding agents) and for CI.

- **Contract and current state:** [docs/STATUS.md](docs/STATUS.md)
- **Design:** [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- **Custom lint rules** (YAML patterns, JS/TS scripts, no build): [docs/CUSTOM_RULES.md](docs/CUSTOM_RULES.md),
  [docs/EXTENSIBILITY.md](docs/EXTENSIBILITY.md)
- **Working on kestrel itself:** [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md)
- **History of past passes:** [docs/HISTORY.md](docs/HISTORY.md)

Status in one line: shadow-run it next to your build first. On the public corpus its compiler
diagnostics match kotlinc's; it is not yet a replacement for `compileKotlin` as a merge gate
(see STATUS.md, "Verified Health Snapshot").

## What you get

| Command | What it does |
|---|---|
| `./gradlew kestrelCheck` | Gradle task of the `dev.kestrel` plugin: runs the source generators (KSP, ...), exports the project model to `build/kestrel/model.json`, runs `kestrel check` |
| `kestrel check [project-dir]` | Type check (kotlinc's diagnostics) and lint (your custom rules, plus the built-in detekt/ktlint rules you select; with type resolution) of an exported model. Re-checks after edits in 0.3-0.7 s on a large project. `--fix` writes auto-corrections, `--checkstyle` prints checkstyle XML, `--base-ref origin/main` lets custom rules compare with a git revision ([CUSTOM_RULES.md](docs/CUSTOM_RULES.md#base-revision---base-ref-git-ref)), `--jdk-home DIR` picks the JDK; lint options below |
| `kestrel lint <paths...>` | Lint files without a Gradle project (custom rules plus the selected built-in rules, configured by `.kestrel/config.yml` over detekt's default config). `--format text\|checkstyle`, `--auto-correct`, `--rules FILE`, lint options below, `--base <dir>` (project directory), `--base-ref <git-ref>` (base revision for custom rules); unknown options and missing paths exit 2, `--` ends the options |
| `kestrel migrate-detekt --from detekt.yml` | Writes `.kestrel/config.yml` from a detekt config, so `kestrel check` and `kestrel lint` need no `detekt.yml`; reports what it left out (see "Moving off `detekt.yml`") |

Exit codes: 0 clean, 1 findings (or stale baseline entries with `--fail-on-stale-baseline`),
2 kestrel could not give a verdict (internal error, missing build output, unchecked session, a
bad option). A kestrel failure is never a silent pass.

### Project files (`.kestrel/`)

kestrel reads its project files from `.kestrel/` at the project root (for `kestrel lint`: the
`--base` directory). None is required.

| File | Contents |
|---|---|
| `.kestrel/config.yml` | kestrel options (`builtinRules`, `failOnStaleBaseline`, `excludes`) and rule configuration in detekt's format (`style: { MaxLineLength: { maxLineLength: 140 } }`), for `kestrel check` and `kestrel lint`. `kestrel migrate-detekt` writes it from a `detekt.yml` |
| `.kestrel/rules.yml` | Custom rules ([docs/CUSTOM_RULES.md](docs/CUSTOM_RULES.md)). Its `scripts:` and `lib:` paths are relative to `.kestrel/`. It applies to every linted task |
| `.kestrel/baseline.json` | The baseline when `--baseline` is not given (write it with `--write-baseline .kestrel/baseline.json`) |

These three files are the whole configuration. Projects that still have a `detekt.yml` move it
over with `kestrel migrate-detekt`; the flags and keys that read detekt's files directly are listed
under "Legacy detekt compatibility".

### Lint options (`kestrel check` and `kestrel lint`)

**Built-in rules are opt-in.** By default kestrel runs only your custom rules (`.kestrel/rules.yml`,
`--rules`), typed ones included under `kestrel check`; detekt's and ktlint's rules run when you
select them, so kestrel can sit next to an existing detekt job without duplicating it:

```yaml
# .kestrel/config.yml
builtinRules: [potential-bugs, style:MagicNumber]   # or: all | detekt | detekt-2.0-alpha.7 | ktlint | true | false
failOnStaleBaseline: true
style:
  MagicNumber:
    ignoreNumbers: ['-1', '0', '1', '2', '100']
```

| Option | Meaning |
|---|---|
| `--builtin-rules LIST` | Built-in rules that run, over `builtinRules` of `.kestrel/config.yml`: presets `all`, `detekt` (every detekt rule set), `ktlint` (the ktlint wrapper); dialect presets `detekt-1.x`, `detekt-2.0-alpha.6`, `detekt-2.0-alpha.7` (`detekt`, with the rule configuration read in that release's dialect: its rule sets and defaults; two of them together are an error); rule sets (`potential-bugs`); rules as reports print them (`style:MagicNumber`); comma-separated; `none` for none. A name that matches nothing is an error. The selected rules still follow the rule configuration (`active`, options) |
| `--custom-only` | Same as `--builtin-rules none` (overrides `.kestrel/config.yml`) |
| `--baseline FILE` | Findings the baseline lists are not reported. Default: `.kestrel/baseline.json` when it exists |
| `--write-baseline FILE` | Writes the run's findings (not `@Suppress`-ed ones, not those `--auto-correct`/`--fix` removed) to `FILE` and reports none of them. Re-running with `--baseline FILE` reports nothing |
| `--fail-on-stale-baseline` | Every baseline entry that suppressed no finding is an error (`error: stale baseline entry: ...` on stderr, `staleBaseline` in `--format json`), and the run exits 1. Needs a baseline (exit 2 without one or when the file is missing). Meant for full runs: a run over part of the project leaves the other files' entries unused |

`kestrel check` lints the compilations' Kotlin sources with type resolution: the custom rules and
the selected built-in rules, configured by `.kestrel/config.yml`. `kestrel lint` reads
`.kestrel/config.yml` of `--base` the same way. Neither needs detekt's Gradle plugin or a
`detekt.yml`. With no rule at all `kestrel check` skips the lint; `kestrel lint` exits 2. The rule
configuration is read in detekt 2.0.0-alpha.6's dialect unless `builtinRules` names a dialect
preset (`detekt-1.x`, `detekt-2.0-alpha.7`); under `kestrel check` a detekt task's own detekt
version wins.

### Moving off `detekt.yml`: `kestrel migrate-detekt`

```sh
kestrel migrate-detekt --from config/detekt/detekt.yml --detekt-version 2.0.0-alpha.7 --dry-run
kestrel migrate-detekt --from config/detekt/detekt.yml --detekt-version 2.0.0-alpha.7
kestrel check --write-baseline .kestrel/baseline.json
```

It writes `.kestrel/config.yml` (`--out FILE`; an existing file is kept unless `--force`;
`--dry-run` prints it instead) from one or more detekt configs (`--from`, repeatable: later files
override earlier ones): `builtinRules` for the rule sets detekt runs under the config (not those
with `active: false`; `ktlint` when the config has its rule set), and every rule set's and rule's
settings as written. With `--detekt-version` the selection is that release's dialect preset
(`builtinRules: [detekt-2.0-alpha.7, ktlint]`), and the rule sets detekt does not run keep their
`active: false`. Its `excludes` always list `build/**` and `**/build/**`: generated sources
(KSP, kapt) in Gradle build directories are not linted. It reads the file back before writing it. On stderr it
reports what it left out: detekt's run settings (`config`, `processors`, the reports, and `build`
except for detekt 1.x), rules the detekt release does not have, and the rule sets of detekt
plugins, which stay in the file as comments to port to `.kestrel/rules.yml`
([docs/CUSTOM_RULES.md](docs/CUSTOM_RULES.md)).

kestrel's baseline format is JSON with one finding per line, sorted, so diffs stay readable. An
entry is the rule, the file relative to the project and detekt's signature of the element (no
line numbers: edits elsewhere in the file keep it valid); `count` is how many findings it covers:

```json
{
  "kestrelBaseline": 1,
  "issues": [
    {"rule":"custom:NoSleep","file":"src/main/kotlin/com/example/Jobs.kt","signature":"Thread.sleep(10)","count":2}
  ]
}
```

```sh
kestrel check . --write-baseline .kestrel/baseline.json   # snapshot today's findings
kestrel check . --fail-on-stale-baseline                  # CI: new findings or stale entries fail
```

### Legacy detekt compatibility

These read detekt's files directly. They keep existing setups working; new setups use
`.kestrel/config.yml` (`kestrel migrate-detekt` writes it from a `detekt.yml`).

| Flag or key | Meaning |
|---|---|
| `kestrel lint --config detekt.yml` | A detekt config under `.kestrel/config.yml` (a `kestrel-rules.yml` next to it applies too) |
| `kestrel check --detekt-config FILE` | The detekt config of every linted task, under `.kestrel/config.yml` |
| `kestrel check --detekt-task NAME`, `detektTasks:` | Lint these detekt tasks of the model (names or paths) instead of the compilations; `kestrelModel` exports detekt tasks only for `detektTasks` or `-Pkestrel.includeDetekt`. Each task's `detekt.yml` and baseline apply under `.kestrel/config.yml` and `--baseline` |
| `kestrel lint --detekt-version 1.23.8`, `detektVersion:` | The config dialect. Use a dialect preset of `builtinRules` instead. `--detekt-version` wins over the preset; a `detektVersion:` of another dialect than the preset is an error |
| `--baseline FILE.xml`, `--write-baseline FILE.xml` | Read and write detekt's `baseline.xml` |
| `detekt.yml` at the root | Read under `.kestrel/config.yml` by `kestrel check` when the model has no detekt tasks |
| `kestrel.yml`, `kestrel-rules.yml` | Read at the root when the `.kestrel/` file is absent; a `kestrel-rules.yml` next to a detekt task's `detekt.yml` applies to that task |

Supported platforms of the released binary: macOS ARM64, Linux x86_64 and Linux ARM64 (GNU).
Needs a JDK (`--jdk-home DIR`, else `JAVA_HOME`, else the system's default JDK: `/usr/libexec/java_home`
on macOS, `java` on `PATH` elsewhere); `kestrel check` exits 2 without one. `./gradlew kestrelCheck` passes
Gradle's own JVM when `JAVA_HOME` is unset.

## Quick start

Releases (tags `v*`, built by `.github/workflows/release.yml`, run by hand on the tag) contain
`kestrel-<target>.tar.gz` (the `kestrel` executable only), the Gradle plugin jar
`kestrel-gradle-plugin-<version>.jar`, the init script `kestrel-init.gradle` that applies it, and a
`.sha256` file for each (`sha256sum -c` format). They also publish the Gradle plugin to GitHub
Packages with the tag's version without `v`. Latest release: **v0.4.2**.

### 1. GitHub Actions

The repository is a composite action. In a Kotlin/Gradle repository:

```yaml
permissions: { contents: read, pull-requests: write }
steps:
  - uses: actions/checkout@v5
  - uses: actions/setup-java@v5
    with: { distribution: temurin, java-version: '21' }
  - uses: agatan/kestrel@v0.4.2
    with: { reporter: github-pr-review }
```

The action downloads the release of its own tag (binary, plugin jar and init script, each checked
with `sha256sum -c`), exports the model with `./gradlew --init-script kestrel-init.gradle
kestrelModel` (the build is not edited), runs `kestrel check`, and posts the findings as review
comments on the pull request through reviewdog. The job fails with kestrel's exit code, and also
when kestrel's checkstyle report is not XML or reviewdog cannot parse it. Inputs
(all optional):

| Input | Default | Meaning |
|---|---|---|
| `mode` | `check` | `check`: model export and `kestrel check` (needs a JDK). `lint`: `kestrel lint` on `paths`, no Gradle |
| `reporter` | `none` | `github-pr-review` or `github-pr-check` post the findings with reviewdog |
| `args` | | Extra arguments for `kestrel check` / `kestrel lint` (whitespace-separated) |
| `working-directory` | `.` | The project (Gradle root) |
| `gradle-args` | `--no-daemon` | Gradle arguments before `kestrelModel` |
| `skip-model` | `false` | `true` when an earlier step wrote `build/kestrel/model.json` |
| `paths` | `.` | What `kestrel lint` lints (lint mode) |
| `fail-on-stale-baseline` | `auto` | `auto`: on when the project's `.kestrel/baseline.json` exists (the working directory, or the `--base` / project directory in `args`) or `args` name a `--baseline` |
| `cache` | `true` | Cache the release assets and restore `build/kestrel/cache` |
| `cache-save` | `auto` | Save the check cache. `auto`: not on pull request events (they restore the entry of the base branch), otherwise yes |
| `version` | the action's tag | The release to run (`v0.4.2`, `latest`); a branch or commit ref runs the latest release |
| `repository` | the action's repository | `owner/name` whose releases provide kestrel |
| `token` | `github.token` | Downloads the release assets (for a private repository it needs read access) and posts the review |

### 2. Try it without editing the project (init script)

Download `kestrel-init.gradle` and `kestrel-gradle-plugin-<version>.jar` of a release into one
directory, put the `kestrel` binary on `PATH`, and apply the plugin to any Gradle project:

```sh
cd /path/to/your/project
./gradlew --init-script /path/to/release/kestrel-init.gradle kestrelModel   # only export the model
kestrel check .                                                         # check the exported model
./gradlew --init-script /path/to/release/kestrel-init.gradle kestrelCheck -Pkestrel.bin="$(command -v kestrel)"
```

The init script loads the jar next to it, else `-Dkestrel.pluginJar=PATH`, else the environment
variable `KESTREL_PLUGIN_JAR`. Use it only for builds that do not apply `dev.kestrel` themselves.
From a checkout: `go build -o bin/kestrel ./cmd/kestrel` and `gradle -p gradle-plugin jar` (the jar
is in `gradle-plugin/build/libs/`, the init script is `gradle-plugin/kestrel-init.gradle`).

### 3. Add the Gradle plugin to a project

In **settings.gradle.kts** (keep `pluginManagement` first):

```kotlin
pluginManagement {
    repositories {
        maven {
            url = uri("https://maven.pkg.github.com/agatan/kestrel")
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
plugins { id("dev.kestrel") version "0.1.17" } // a published tag's version

// Optional: the binary version defaults to the plugin version, the repository to agatan/kestrel.
kestrel {
    version = "0.1.17"
    repository = "agatan/kestrel"
}
```

Credentials: set `gpr.user=<GitHub username>` and `gpr.key=<PAT>` in `~/.gradle/gradle.properties`,
or `GITHUB_ACTOR` and `GITHUB_TOKEN`. For GitHub Packages the PAT needs `read:packages` and access
to the repository; downloading release assets needs repository read access (classic PAT: `repo`;
fine-grained PAT: Contents read). Authorize organization SSO if required. Never commit tokens.
The binary downloader reads the Gradle property `kestrel.githubToken`, then `gpr.key`, then the
environment variable `GITHUB_TOKEN`; use `kestrel.githubToken` when release access needs a different
token from Maven package access.

### 4. Run it

```sh
./gradlew kestrelCheck                    # [-Pkestrel.fix] [-Pkestrel.skipGenerators] [-Pkestrel.includeDetekt]
./gradlew kestrelModel                    # only export build/kestrel/model.json
kestrel check <project-dir>               # re-check with the exported model (inner loop)
kestrel lint <paths...>                   # lint files without a project
```

`kestrelCheck` downloads the matching release through the GitHub REST API at execution time (needs
`tar` on `PATH`), verifies its SHA-256 and installs it atomically at
`<gradleUserHome>/caches/kestrel/<version>/<target>/kestrel`; an existing executable is reused (clear
that entry when switching repositories for the same version). Configuration and `kestrelModel`
never download. To use a local build or another binary set `kestrel { binary = "/path/to/kestrel" }`
or pass `-Pkestrel.bin=/path/to/kestrel` (highest priority; it bypasses platform detection and
downloading; `binary = "kestrel"` searches `PATH`). Unsupported platforms get an error with these
instructions.

## Agent skill for custom rules

[`skills/kestrel-rules/`](skills/kestrel-rules/SKILL.md) is an Agent Skill that teaches a coding
agent to configure kestrel and write custom rules: which tier to pick (YAML pattern, JS/TS script,
typed, two-phase, `--base-ref`), safe auto-fixes, baselines, a pitfalls checklist, the full
YAML and JS API reference, and a cookbook of recipes checked against the binary. Install it by
copying the directory to where your agent loads skills. For Claude Code, that is the project's
`.claude/skills/` or your `~/.claude/skills/`:

```sh
cp -R skills/kestrel-rules <your-project>/.claude/skills/   # this project only
cp -R skills/kestrel-rules ~/.claude/skills/                # every project
```

The agent then uses it when you ask it to add, debug or review `.kestrel/config.yml`,
`.kestrel/rules.yml` or the rule scripts.

## How the Gradle task behaves

- **Generators.** `kestrelCheck` runs the source generators first (KSP and other build dependencies
  of the compile tasks' sources) and the tasks that produce classpath artifacts that are not
  compilation outputs (shadow jars, jars of generated classes). They run when their inputs
  changed and read classes already on disk: compilations, jars and resource copies that already
  have an output are disabled in kestrel builds. KSP needs compiled dependencies, so without a
  build cache hit the KSP step compiles the modules it depends on; this dominates the end-to-end
  time. `-Pkestrel.skipGenerators` runs none of it. The `kestrel` CLI itself never starts Gradle.
- **Project settings.** `.kestrel/config.yml` holds kestrel-only settings in detekt config format
  (rules on/off, parameters) plus `excludes` (globs relative to the root, files not linted),
  `builtinRules` and `failOnStaleBaseline` (see "Project files" and "Lint options"). Custom
  rules: `.kestrel/rules.yml` ([docs/CUSTOM_RULES.md](docs/CUSTOM_RULES.md)).
- **Lint.** Built-in rules run only when selected (`builtinRules`). The rules lint the
  compilations. With detekt tasks (legacy `detektTasks`, `--detekt-task`) kestrel lints each
  with type resolution (the plain `detekt` task without), so typed rules a project's plain
  `detekt` task never ran can report existing violations. detekt 1.x configs are read as detekt
  1.23.8. Rules shipped in detekt plugin jars (JVM) do not run; `kestrel check` warns about their
  active rules, and they can be ported as custom rules.
- **Incremental cache** (`build/kestrel/cache/`): output and exit code are byte-identical to an
  uncached run; a session is re-analyzed only when the contents of its sources or binary
  classpath, its settings, or the declarations of a compilation it depends on change. Keys are
  content hashes, so the directory can be restored on another machine (for example with
  `actions/cache` keyed by the Gradle files) and still hit although every file has a new
  modification time. `kestrel check --explain-cache` prints on stderr the hits and why each
  missed session missed, sessions with the same reasons grouped:

  ```
  cache: 1 hits, 2 misses of 3 sessions
  cache: session :core:compileKotlin: miss (source changed: core/src/main/kotlin/com/example/Foo.kt)
  cache: 2 sessions: miss (upstream export changed: :core:compileKotlin): :app:compileKotlin, :web:compileKotlin
  ```

  Other reasons: `classpath changed: <jar or class directory>`, `settings changed`,
  `environment changed: kestrel executable or JDK`, `no cached entry`, and `typed lint results
  not cached` (the session hit, but files linted with type resolution have no cached result).
  Jars and class directories are hashed again only when their size or modification time
  changed. `--no-stat-cache` (the default when `CI=true`) hashes them on every run, so a restore
  that repeats a timestamp cannot hide a changed jar. A damaged cache file is ignored with a
  warning, never reused in part.
- **Configuration cache.** `kestrelModelPart`, `kestrelModel`, `kestrelCheck` and the skipping of compiled
  outputs are compatible; opt in with `org.gradle.configuration-cache=true` or
  `--configuration-cache`. The consumer's own build logic must be compatible too.

### Experimental headers

The `-Pkestrel.experimentalHeaders` mode of the plugin needs a binary with the `headers` command, an
experiment of the former Rust implementation that the Go implementation does not have (see
STATUS.md, Non-Goals). Leave it off.

## Develop

kestrel is a single Go module: `go build -o bin/kestrel ./cmd/kestrel`, `go test ./...`, `go vet ./...`.
Go and JDK setup, test data, heavy-command rules and the conformance suite are in
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md). Plugin tests: `gradle -p gradle-plugin test`
(`KestrelHeadersTest` uses `bin/kestrel` or `-Pkestrel.testBinary=...`, downloads the Kotlin
2.4.21 / KSP 2.3.12 / detekt Gradle plugins, and is skipped when the binary is missing). Local
plugin: `gradle -p gradle-plugin publishToMavenLocal` (default version 0.4.2; override with
`-Pversion=...`), then add `mavenLocal()` to the consumer's `pluginManagement` repositories and
set `kestrel { binary = "/path/to/kestrel/bin/kestrel" }`.

## License

Apache-2.0, see [LICENSE](LICENSE) and [NOTICE](NOTICE).
