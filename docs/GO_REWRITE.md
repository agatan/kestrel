# Go rewrite of ktrs

Owner's direction (2026-11-30): "Turn CI off once and start the port. Compatibility and performance
are everything." This file is the plan, the design rules and the current state of the Go port.
The Rust ktrs stays in the tree, unchanged, as the **correctness oracle** and the **speed
baseline**. A Go module replaces a Rust crate only when the module is identical to the crate on
the corpora and at least as fast.

## Layout

| Path | Role |
|---|---|
| `crates/`, `Cargo.toml` | the Rust ktrs. Not modified by the port, except for the oracle crate |
| `crates/ktrs_oracle` | `ktrs-oracle`: Rust reference dumps (tokens, PSI tree) and in-process timings |
| `go/go.mod` | module `github.com/agatan/ktrs/go`, Go 1.27 (`go/mise.toml`) |
| `go/cmd/ktrs` | the Go `ktrs` binary |
| `go/cmd/ktrsdiff` | compares Go with Rust: `ktrsdiff tokens [dir...]`, `ktrsdiff bench [-iters N] [dir...]` |
| `go/internal/cli` | the port of `crates/ktrs/src/lib.rs`: commands, flags, exit codes, the `--format json` document |
| `go/internal/syntax` | the port of `ktrs_syntax`. `kind_gen.go` is generated from `kind.rs` (`go generate`) |
| `go/internal/oracle` | the differential harness: corpus listing, Rust digests, per-file comparison, benchmarks |

## Roadmap

Each phase ends when the oracle diff of the phase is empty on the corpora and its benchmark
against Rust is recorded below. Line counts are of the Rust source.

| Phase | Go package | Rust source | Oracle check |
|---|---|---|---|
| 1 CLI skeleton, lexer | `internal/cli`, `internal/syntax` | `ktrs` CLI parsing, `ktrs_syntax/lexer.rs` | token streams; CLI exit codes and output (**done**) |
| 2 Parser | `internal/syntax` | `builder.rs`, `tree.rs`, `parsing/` (~6.2k) | `ktrs-oracle tree` dumps; PSI test data (`psi_testdata.rs`) |
| 3 AST and navigation | `internal/syntax/ast` | `ast/`, `nav*.rs` (~3.5k) | through phase 5 |
| 4 Binary dependencies | `internal/jvm`, `internal/java` | `ktrs_jvm`, `ktrs_java` (~20k) | class and metadata dumps |
| 5 Name resolution, type checker | `internal/hir`, `internal/sema`, `internal/resolve` | `ktrs_hir_builder`, `ktrs_sema`, `ktrs_resolve`, `ktrs_semantic` (~138k) | diagnostics: everyday corpus, conformance baselines, public corpus |
| 6 IR / lowering: JVM declaration headers | `internal/headers` | `ktrs headers` (experimental) | header class files byte for byte |
| 7 Lint | `internal/lint` | `ktrs_lint` (~122k) | lint findings on the corpora |
| 8 CLI and Gradle plugin | `internal/cli`, `internal/project` | `ktrs` (~4.2k), `ktrs_project` | `ktrs check` JSON on real projects; the plugin calls the Go binary |

ktrs generates no bytecode: kotlinc builds the artifacts (docs/STATUS.md section 1). The only
JVM output is the experimental declaration headers (phase 6). Bytecode generation would be a new
contract, and the owner has not decided on it.

## Performance design

- **Flat arrays and indices, not pointer graphs.** Tokens are `[]Kind` + `[]uint32` start offsets.
  The tree uses the same layout (kinds, starts, subtree ends in parallel slices, `NodeID uint32`),
  as `tree.rs` does. The GC then scans a few large pointer-free slices instead of millions of
  objects.
- **Zero allocations in steady state.** Each worker keeps its buffers (`syntax.Lexer` reuses its
  token arrays and state stack). `testing.AllocsPerRun` tests assert 0 allocations. Strings are
  byte ranges into the source, never copies.
- **Table-driven hot loops.** The first byte of a token dispatches through a 256-entry class table
  (a jump table, not a comparison chain). Identifiers use an ASCII fast path. A
  (first letter, length) bit table rules out most keyword lookups.
- **File-level parallelism.** Lexing, parsing and per-file checks run on a worker pool of
  `GOMAXPROCS` goroutines, with one buffer set per worker. Phases synchronize between files, not
  inside them. No global mutable state.
- **Measure continuously.** Run `go test -bench . -cpuprofile` and read the result with
  `go tool pprof`. Run `ktrsdiff bench` against Rust after every change to a hot path. Try PGO
  (`default.pgo`) from phase 2, when there is a profile of a full pipeline.
- **Unicode parity.** Identifier classes are Rust's `char::is_alphabetic` / `is_alphanumeric`
  (Alphabetic = L + Nl + Other_Alphabetic; alphanumeric adds N). Go's and Rust's Unicode versions
  can differ: the corpus diff is the check.

## Differential testing

`go test ./...` runs the differential tests when the Rust binaries are built. Without them the
tests are skipped with the build command; `KTRS_REQUIRE_ORACLE=1` makes a missing binary fail
the test instead.

```sh
scripts/heavy.sh cargo build --release -p ktrs_oracle -p ktrs   # the oracle and the Rust CLI
cd go && go test ./... && go vet ./...
go run ./cmd/ktrsdiff tokens                  # per-file token diff on the vendored corpora
go run ./cmd/ktrsdiff bench -iters 20         # Rust vs Go lexer, single thread
go test ./internal/oracle -run '^$' -bench . -benchmem
```

- Corpus: `third_party/kotlin` (upstream test data) and `crates/ktrs_resolve/tests/everyday`,
  14,832 files and 15.0 MB. Set `KTRS_DIFF_CORPUS=dir1:dir2` to use other directories.
- Files are compared by FNV-1a digest of the dump (`ktrs-oracle digest`). For a file that
  differs, the harness reports the first differing dump line.
- `TestCLIMatchesRust` runs both binaries with 17 argument lists. It compares exit code, stdout
  (including the `--format json` document) and stderr byte for byte.
- `FuzzTokenize` checks that the tokens cover the input in order and rebuild it exactly.

## Measured (2026-11-30, Apple M6, 12 cores, 32 GB; single thread unless noted)

Rust release build (`lto = "fat"`, mimalloc), Go 1.27.4. One "pass" lexes or parses all 14,832
corpus files from memory.

| Measure | Rust | Go | Go/Rust |
|---|---|---|---|
| Lexer, time per pass | 22.3-24.1 ms (620-670 MB/s) | reused `Lexer`: 25.0-25.2 ms (~600 MB/s, 6.4 ns/token) | 1.05-1.10x |
| Lexer, fresh token arrays per file | 22.3-24.1 ms | 26.7-26.9 ms | 1.11-1.18x |
| Lexer, allocated per pass | 39.0 MB, 38,037 allocs | reused: 0 B, 0 allocs; fresh: 39.5 MB, 38,449 allocs | |
| Token streams identical | | 14,832/14,832 files | |
| Parser, time per pass | 128.6 ms (117 MB/s) | not ported yet | |
| Parser, allocated per pass | 1.59 GB, 406,349 allocs | | |
| `ktrs-oracle bench parse` (one pass + load), whole process | 0.44 s, 51 MB max RSS | | |
| `ktrs lint` on the corpus, end to end (161 default rules, all cores) | 0.27-0.30 s wall, 1.3 s user, 370-394 MB max RSS | not ported yet | |

The end-to-end `ktrs check` baseline is the C4 row of docs/STATUS.md (8-clone detekt workload:
cold 2.14 s, 3.25 GB). That workload is not on this machine. Measure it again before phase 5 ends.

## Phase 2 (next): parser

1. Port `builder.rs` (markers, rollback, whitespace binders, lazy reparse) and `tree.rs` (flat
   tree, `debug_dump`) as they are. Tree dumps must match byte for byte.
2. Port `parsing/` one Java-derived file at a time (`abstract_parsing`, `kotlin_parsing`,
   `expression_parsing`). Keep the Rust function names, so a reviewer can read the two
   implementations side by side.
3. Add `CompareTrees` (`ktrs-oracle digest tree`) to the harness and the PSI test-data test.
4. Target: identical trees on all 14,832 files. Parse time at most that of Rust (128.6 ms per
   pass), and far less than Rust's 1.59 GB allocated per pass.
