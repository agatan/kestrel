# Developing kestrel

Rules and setup for people and agents who change kestrel. The product and its quick start are in
[README.md](../README.md), the current state and plan in [STATUS.md](STATUS.md), the design in
[ARCHITECTURE.md](ARCHITECTURE.md). The rules of `CLAUDE.md` (read automatically by coding
agents) are the short form of "Rules" below.

kestrel is one Go module (`github.com/agatan/kestrel`) at the repository root: `cmd/kestrel` is the CLI,
`internal/` the implementation, `gradle-plugin/` the Gradle plugin. Until 2026-12 it was a Rust
workspace with a Go port next to it; the Rust implementation was removed when the Go one matched
it everywhere ([GO_REWRITE.md](GO_REWRITE.md) is the record of the port).

## Rules

1. Read STATUS.md and ARCHITECTURE.md first.
2. Update STATUS.md when a milestone lands (numbers, done/next), so work can be handed over at
   any time. STATUS.md stays one snapshot of at most 200 lines; dated logs go to
   [HISTORY.md](HISTORY.md) (see STATUS.md, "Maintenance Rules").
3. Heavy commands only through `scripts/heavy.sh` (a machine-wide lock; a full conformance run
   once took 31 GB and concurrent runs crashed the machine): `go test ./...`, the conformance
   suite, `kestrel check` / `kestrel lint` on large projects. Iterate on subsets with
   `KESTREL_CONFORMANCE_FILTER=<dir>`. At most 3 concurrent agents.
   ```sh
   KESTREL_CONFORMANCE=1 scripts/heavy.sh go test ./internal/conformance -run '^TestCheckersConformance$' -v
   scripts/heavy.sh ./bin/kestrel check <project-dir>
   ```
4. Never wait for other goroutines' work inside a `sync.Once`/`sync.OnceValue` initializer when
   that work can need the same initializer (deadlock).
5. Commit with explicit paths (`git add <paths>`), never `git add -A`: other agents work in the
   same tree. Push through the SSH/HTTPS remote `origin` on request only.
6. Never swallow errors. A kestrel failure is never a silent pass (contract C5).
7. Never commit anything from the private reference project (code, names, rule semantics); call
   it "the private reference project" in anything committed.

## Environment setup

- Toolchain: Go (the version is in `mise.toml`; `mise x -- go ...` runs it) and a JDK 21. On
  macOS: `brew install mise openjdk@21`, and in every shell
  ```sh
  export JAVA_HOME=/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home
  ```
  The tests and the conformance suite need `JAVA_HOME`. On Linux set `JAVA_HOME` or have `java`
  on `PATH`; the CLI discovers `java.home`.
- Build: `go build -o bin/kestrel ./cmd/kestrel` (`cmd/kestrel/default.pgo` is applied). Tests:
  `scripts/heavy.sh go test ./...` and `go vet ./...` (also `GOOS=linux go vet ./cmd/kestrel/...`
  for the Linux-only files). `KESTREL_REQUIRE_ENV=1` turns the skips of tests whose environment
  (jars, JDK, the conformance environment) is missing into failures, as CI runs them.
- Test data: the upstream Kotlin test data is vendored in `third_party/kotlin` (`v2.4.21`, pinned
  in `third_party/kotlin/COMMIT`, refreshed by `scripts/sync_kotlin_testdata.sh`); the
  everyday-error corpus is `testdata/everyday`, the compiled JVM fixtures `testdata/jvm`. Rule
  ports follow detekt (`~/repos/src/github.com/detekt/detekt`, v2.0.0-alpha.6) and ktlint
  (`~/repos/src/github.com/pinterest/ktlint`, 1.8.0).
- Jars the tests and `scripts/kotlinc.sh` read: from Maven Central into the Gradle cache layout
  (`~/.gradle/caches/modules-2/files-2.1/<group>/<artifact>/<version>/<sha1>/`): kotlin-stdlib
  2.4.21 and 2.3.21, kotlin-compiler-embeddable, kotlin-script-runtime, kotlin-reflect,
  kotlin-daemon-embeddable 2.4.21, kotlinx-coroutines-core-jvm and -test-jvm 1.10.2,
  org.jetbrains:annotations 26.0.2 (`scripts/ci/test_jars.txt`;
  `scripts/ci/fetch_test_jars.sh --check` fails on a missing one: tests skip without their jars
  unless `KESTREL_REQUIRE_ENV=1`). The mock JDK of the conformance suite: run
  `scripts/ci/fetch_kotlin_test_env.sh` once per checkout (the minimal stdlib jar is vendored in
  `third_party/kotlin_test_env/`, built by `scripts/build_minimal_stdlib.sh`). The suite reads the
  dependency modules of multi-module tests in binary form, as kotlinc's runner does: run
  `scripts/ci/build_kotlin_test_modules.sh` once (kotlinc 2.4.21 and javac compile them into the
  cache next to the mock JDK; a missing module is a CRASH line).
- Gradle plugin: Gradle on `PATH` (no wrapper is included): `gradle -p gradle-plugin build`.
- The reference worktree's build pins a released plugin; to export a model there with the plugin
  of this checkout run `./gradlew --include-build <kestrel>/gradle-plugin kestrelCheck -Pkestrel.bin=<binary>`
  (the model must list `outputs`).

## Measuring (the levers)

| Question | Lever |
|---|---|
| Does kestrel agree with kotlinc on one file? | `scripts/kotlinc.sh` against `bin/kestrel check` / `kestrel lint` |
| Upstream conformance (the kotlinc 2.4.21 checker test data) | `internal/conformance` (`KESTREL_CONFORMANCE=1`, through `scripts/heavy.sh`): a per-line ratchet against `internal/conformance/testdata/checkers.txt` (a new FP/FN/CRASH line fails; `KESTREL_CONFORMANCE_BLESS=1` after an improvement or a deliberate trade, committed with the change). The scored factories are `internal/conformance/testdata/scored_factories.txt`; `KESTREL_CONFORMANCE_EXTRA_FACTORIES=A,B` measures unscored ones |
| Ranking of a report | `scripts/conformance_triage.py REPORT [--valid] [--diff OLD NEW]` (`KESTREL_CONFORMANCE_OUT` writes the report) |
| Lint rules (C3) | golden tests: `internal/harness` `TestLintSnippets` / `TestLintSnippetsAutoCorrect` / `TestTypedLintSnippets` (the Kotlin snippets of detekt's and ktlint's rule specs, `testdata/lint`), `TestLintCorpus` / `TestTypedLintCorpus` (the corpora), `internal/check` `TestCheckLint`; `KESTREL_LINT_BLESS=1` rewrites the golden files after a deliberate change, committed with it |
| Everyday mistakes (C2) | `testdata/everyday/` (README: add a case, regenerate expectations with `scripts/everyday_expectations.sh`) |
| Real projects (C1) | `scripts/public_corpus/` (README: projects, `run.sh`, `ci.sh`, pinned results in `projects.tsv`) |
| Speed (C4) | `scripts/perf/` (`setup.sh`, `bench.sh`, `verify.sh` byte-identity gate, `determinism.sh` across GOMAXPROCS, `oracle.sh` both over several workloads, `profile.sh`), `KESTREL_PERF_COUNTERS` (`internal/perfcount`), `KESTREL_CPUPROFILE`, `KESTREL_MEMPROFILE` (`KESTREL_MEMPROFILE_RATE`), `KESTREL_TRACE`, `KESTREL_MEMSTATS` (allocation, GC cycles, peak HeapInuse, HeapSys, HeapReleased), `KESTREL_GCPOLICY=gogc=<n>,k=<factor>,min=<MiB>` (GC policy parameters, `cmd/kestrel/gcpolicy.go`), instruction count `scripts/ci/instruction_count.sh` |
| Language feature table vs the released compiler | `scripts/language_features/dump.sh` (writes `internal/project/data/`) |

CI (`.github/workflows/ci.yml`): vet, build, `go test ./...`, the race detector on the parallel
checks, the Gradle plugin tests, the checker conformance ratchet, and optionally the public corpus
and the instruction count. Its automatic triggers are paused (see the file's header): run it by
hand with `gh workflow run ci.yml`. `release.yml` has no trigger either: push the tag, then
`gh workflow run release.yml --ref vX.Y.Z`. After merging several branches, re-run the
conformance suite on the merged tree before blessing: twice a merge produced false diagnostics
neither branch had.

## Working with several agents

- Give each agent a disjoint area (by file) and make it read `git log main..<other branches>`
  before each cause: three fixes were once made twice.
- One commit per cause; the checker registry (`internal/resolve/checkers/registry_gen.go`) lists
  one checker per line so branches adding checkers do not conflict.
- An agent brief contains: read `CLAUDE.md` and STATUS.md, use `scripts/heavy.sh`, commit with
  explicit paths, update STATUS.md at milestones, work in its own worktree.
- Delegating self-contained tasks to Codex worked for non-overlapping areas. Codex jobs cannot
  write the shared checkout's `.git` nor anything under `~/.cache`: give them a clone under the
  temporary directory and `git fetch <clone> <branch>:<branch>`; they cannot run scripts that
  write into a reference worktree outside that clone.
- The API rate limit is account-wide (coordinator included). Agents must commit per cause;
  resuming is a message to the same thread (same worktree).

## Releases

`.github/workflows/release.yml`, run by hand on a tag `vX.Y.Z` that matches `Version` in
`internal/cli/cli.go`: the CI workflow, native builds for macOS ARM64, Linux x86_64 and Linux
ARM64, a GitHub Release with `kestrel-<target>.tar.gz` and `.tar.gz.sha256`, then the Gradle plugin
published with the tag's version without `v` to GitHub Packages. Release only from green CI.
Before a release run `scripts/perf/bench.sh` and `scripts/ci/instruction_count.sh`, the public
corpus, and the private reference project check (see STATUS.md, Drift Warnings). Kotlin upgrade
of a consumer: regenerate the language feature table, update the message table
(`internal/resolve/resolver/message_table_gen.go`), run the corpora against the new kotlinc.
