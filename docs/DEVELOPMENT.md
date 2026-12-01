# Developing ktrs

Rules and setup for people and agents who change ktrs. The product and its quick start are in
[README.md](../README.md), the current state and plan in [STATUS.md](STATUS.md), the design in
[ARCHITECTURE.md](ARCHITECTURE.md). The rules of `CLAUDE.md` (read automatically by coding
agents) are the short form of "Rules" below.

## Rules

1. Read STATUS.md and ARCHITECTURE.md first.
2. Update STATUS.md when a milestone lands (numbers, done/next), so work can be handed over at
   any time. STATUS.md stays one snapshot of at most 200 lines; dated logs go to
   [HISTORY.md](HISTORY.md) (see STATUS.md, "Maintenance Rules").
3. Heavy commands only through `scripts/heavy.sh` (a machine-wide lock; a full conformance run
   once took 31 GB and concurrent runs crashed the machine): `cargo build --release`,
   `cargo test --release`, conformance runners, `ktrs check` / `ktrs lint` on large projects.
   Iterate on subsets with `KTRS_CONFORMANCE_FILTER=<dir>`. At most 3 concurrent agents.
   ```sh
   scripts/heavy.sh cargo test --release -p ktrs_resolve --test conformance_body -- --ignored --nocapture
   scripts/heavy.sh ./target/release/ktrs check <project-dir>
   ```
4. Never run rayon parallel work inside a `OnceLock`/`Once` initializer (it deadlocks the pool).
5. Commit with explicit paths (`git add <paths>`), never `git add -A`: other agents work in the
   same tree. Push through the SSH/HTTPS remote `origin` on request only.
6. Never swallow errors. A ktrs failure is never a silent pass (contract C5).
7. Never commit anything from the private reference project (code, names, rule semantics); call
   it "the private reference project" in anything committed.
8. Never build the debug profile. Remove worktrees and `target` directories of merged work.
9. Never point `CARGO_TARGET_DIR` of a worktree at the main checkout's `target`: workspace
   members are hashed by their path relative to the workspace root, so the worktree's artifacts
   replace the main tree's and mtimes keep them (a stale parser once silently passed a syntax
   case).

## Environment setup

- Toolchain: `rustup` (the pinned version is in `rust-toolchain.toml`) and a JDK 21. On macOS:
  `brew install rustup openjdk@21`, and in every shell
  ```sh
  export PATH=/opt/homebrew/opt/rustup/bin:/opt/homebrew/opt/openjdk@21/bin:$PATH
  export JAVA_HOME=/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home
  ```
  If cargo runs through a build-cache shim (`~/.cargo/config.toml`), the shim finds cargo only
  with the rustup directory on `PATH`. The probe and the suites need `JAVA_HOME`. On Linux set
  `JAVA_HOME` or have `java` on `PATH`; the CLI discovers `java.home`.
- Profiles: iterate with `iter` (no LTO, incremental: clean build ~40 s, a change in
  `ktrs_resolve` a few seconds): `cargo test --profile iter ...`. `release` (fat LTO, ~2.5
  minutes per link) is for measurements, the public corpus and releases.
- Test data: the upstream Kotlin test data is vendored in `third_party/kotlin` (`v2.4.21`, pinned
  in `third_party/kotlin/COMMIT`, refreshed by `scripts/sync_kotlin_testdata.sh`). Scripts that
  read upstream compiler sources (e.g. `scripts/checker_coverage.py`) need a Kotlin checkout
  (blobless sparse clone with `compiler/fir/checkers`, `compiler/frontend.common`) at
  `~/repos/src/github.com/JetBrains/kotlin` or `KOTLIN_REPO`. Rule ports follow detekt
  (`~/repos/src/github.com/detekt/detekt`, v2.0.0-alpha.6) and ktlint
  (`~/repos/src/github.com/pinterest/ktlint`, 1.8.0).
- Jars the tests and `scripts/kotlinc.sh` read: from Maven Central into the Gradle cache layout
  (`~/.gradle/caches/modules-2/files-2.1/<group>/<artifact>/<version>/<sha1>/`): kotlin-stdlib
  2.4.21 and 2.3.21, kotlin-compiler-embeddable, kotlin-script-runtime, kotlin-reflect,
  kotlin-daemon-embeddable 2.4.21, kotlinx-coroutines-core-jvm and -test-jvm 1.10.2,
  org.jetbrains:annotations 26.0.2 (`scripts/ci/test_jars.txt`;
  `scripts/ci/fetch_test_jars.sh --check` fails on a missing one: suites skip silently without
  their jars). The mock JDK of the conformance runners: run
  `scripts/ci/fetch_kotlin_test_env.sh` once per checkout (the minimal stdlib jar is vendored in
  `third_party/kotlin_test_env/`, built by `scripts/build_minimal_stdlib.sh`). The Go checker
  suite reads the dependency modules of multi-module tests in binary form, as kotlinc's runner
  does: run `scripts/ci/build_kotlin_test_modules.sh` once (kotlinc 2.4.21 and javac compile them
  into the cache next to the mock JDK; a missing module is a CRASH line).
- Gradle plugin: Gradle on `PATH` (no wrapper is included): `gradle -p gradle-plugin build`.
- The reference worktree's build pins a released plugin; to export a model there with the plugin
  of this checkout run `./gradlew --include-build <ktrs>/gradle-plugin ktrsCheck -Pktrs.bin=<binary>`
  (the model must list `outputs`).

## Measuring (the levers)

| Question | Lever |
|---|---|
| Does ktrs agree with kotlinc on one file? | `scripts/probe.sh` (runs the `probe` example of `target/iter`: rebuild it with `cargo build --profile iter -p ktrs_resolve --example probe` after a change) and `scripts/kotlinc.sh` |
| Upstream conformance (checker, body, stable body) | the three suites in `crates/ktrs_resolve/tests/conformance_*.rs` (ignored tests, run through `scripts/heavy.sh`), compared line by line with `crates/ktrs_resolve/tests/conformance_baseline/*.txt` by `scripts/ci/conformance_ratchet.py` (a new FP/FN line fails; `--bless` after an improvement or a deliberate trade, committed with the change) |
| Which upstream tests ktrs lets pass | `scripts/verdict_misses.py`; ranking of a report: `scripts/conformance_triage.py REPORT [--valid] [--diff OLD NEW]` |
| Is every reported factory scored? | `tests/factory_inventory.rs` (normal test); `KTRS_CONFORMANCE_EXTRA_FACTORIES=A,B` measures an unscored one; `scripts/checker_coverage.py` lists factories ktrs never reports |
| Everyday mistakes (C2) | `crates/ktrs_resolve/tests/everyday/` (README: add a case, regenerate expectations with `scripts/everyday_expectations.sh`); ratchet test `tests/everyday_corpus.rs`, re-bless with `KTRS_EVERYDAY_BLESS=1`; mutants: `scripts/mutants.sh` |
| Real projects (C1) | `scripts/public_corpus/` (README: projects, `run.sh`, `ci.sh`, pinned results in `projects.tsv`) |
| Speed (C4) | `scripts/perf/` (`setup.sh`, `bench.sh`, `verify.sh` byte-identity gate, `profile.sh`), instruction budget `scripts/ci/instruction_count.sh` (budget in `scripts/ci/instruction_budget.tsv`) |
| Language feature / message tables vs the released compiler | `scripts/language_features/dump.sh`, `scripts/gen_message_table.sh 2.4.21`, `scripts/messages/compare_conformance.sh` |

CI (`.github/workflows/ci.yml`): iter-profile workspace tests, the three suites against the
baselines, and optionally the public corpus and the instruction budget. Its automatic triggers are
paused (see the file's header): run it by hand with `gh workflow run ci.yml`. `release.yml` has no
trigger either: push the tag, then `gh workflow run release.yml --ref vX.Y.Z`.
Go port (`go/`): `cd go && go test ./... && go vet ./...`, see [GO_REWRITE.md](GO_REWRITE.md). After merging several
branches, re-run the three suites on the merged tree before blessing: twice a merge produced
false diagnostics neither branch had.

## Working with several agents

- Give each agent a disjoint area (by file) and make it read `git log main..<other branches>`
  before each cause: three fixes were once made twice.
- One commit per cause; the checker registries (`checkers/common.rs`, `checkers/jvm.rs`) list one
  checker per line so branches adding checkers do not conflict.
- An agent brief contains: read `CLAUDE.md` and STATUS.md, use `scripts/heavy.sh`, commit with
  explicit paths, update STATUS.md at milestones, work in its own worktree.
- Delegating self-contained tasks to Codex worked for non-overlapping areas. Codex jobs cannot
  write the shared checkout's `.git` nor anything under `~/.cache`: give them a clone under the
  temporary directory and `git fetch <clone> <branch>:<branch>`; they cannot run scripts that
  write into a reference worktree outside that clone.
- The API rate limit is account-wide (coordinator included). Agents must commit per cause;
  resuming is a message to the same thread (same worktree).

## Releases

Tags `v*` trigger `.github/workflows/release.yml`: native builds for macOS ARM64, Linux x86_64 and
Linux ARM64, a GitHub Release with `ktrs-<target>.tar.gz` and `.tar.gz.sha256`, then the Gradle
plugin published with the tag's version without `v` to GitHub Packages. Release only from green
CI. Before a release run `scripts/perf/bench.sh` and `scripts/ci/instruction_count.sh`, the
public corpus, and the private reference project check (see STATUS.md, Drift Warnings). Kotlin
upgrade of a consumer: regenerate the message table and the language feature table, run the
corpora against the new kotlinc.
