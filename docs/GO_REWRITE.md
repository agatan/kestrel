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
| `go/cmd/ktrsdiff` | compares Go with Rust: `tokens`, `trees`, `mutants [-n N] [-seed S]`, `bench [-iters N]` (optional dirs), `dump <file>` |
| `go/internal/cli` | the port of `crates/ktrs/src/lib.rs`: commands, flags, exit codes, the `--format json` document |
| `go/internal/syntax` | the port of `ktrs_syntax`: lexer, builder, flat tree, parser. `kind_gen.go` is generated from `kind.rs` (`go generate`), `tokensets.go` was extracted from `parsing/*.rs` by a script |
| `go/cmd/*/default.pgo` | CPU profile of the lexer and parser benchmarks, used by `go build` for profile-guided optimization |
| `go/internal/oracle` | the differential harness: corpus listing, Rust digests, per-file comparison, benchmarks |

## Roadmap

Each phase ends when the oracle diff of the phase is empty on the corpora and its benchmark
against Rust is recorded below. Line counts are of the Rust source.

| Phase | Go package | Rust source | Oracle check |
|---|---|---|---|
| 1 CLI skeleton, lexer | `internal/cli`, `internal/syntax` | `ktrs` CLI parsing, `ktrs_syntax/lexer.rs` | token streams; CLI exit codes and output (**done**) |
| 2 Parser | `internal/syntax` | `builder.rs`, `tree.rs`, `parsing/` (~6.2k) | `ktrs-oracle tree` dumps on the corpus, on mutants and on fuzz inputs (**done**) |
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
- **Zero allocations in steady state.** Each worker keeps its buffers: `syntax.Lexer` reuses its
  token arrays and state stack, `syntax.Parser.ParseInto` reuses the lexer, the builder's
  production and marker arenas and the output `Tree`. `testing.AllocsPerRun` tests assert it.
  Strings are byte ranges into the source, never copies; error messages are constants.
- **Shapes that stay on the stack.** No interfaces or closures on hot paths. For example, the
  token stream patterns are one concrete struct, and the grammar callbacks are method values
  such as `(*Parser).parseExpression`.
- **Inlinable fast paths.** `at`, `_at` and `atSet` compare the cached token inline and call a
  slow path only for `EOL_OR_SEMICOLON` and soft keywords. `IsTrivia` and `IsComment` are one
  range check (a test pins the kind order).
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

## Limits and robustness

The Go port fails with an error where the Rust ktrs would overflow or crash. It never produces
a different tree for an input that Rust parses.

- `syntax.MaxSourceLen` (2 GiB - 1): `Tokenize` and `ParseInto` return `ErrSourceTooLarge` for a
  longer source. Token offsets are uint32, and so are token and node indices. The builder also
  checks its production, marker and node arenas before an index could wrap.
- `syntax.MaxNesting` (50,000): each recursion choke point of the grammar counts one level.
  The choke points are prefix expressions (every expression passes through them), type
  references, statement lists, member declarations and annotated block-level expressions.
  Beyond the limit, `ParseInto` returns `ErrNestingTooDeep`. The Rust ktrs parses on 64 MiB
  stacks, about 32,000 levels. `TestNestingLimit` checks each recursive shape at the limit.
- Linear time where Rust is quadratic, with identical output:
  - `$` runs outside strings: the lexer remembers the end of the run.
  - Nested unclosed blocks and lambdas: `skipBalancedBlock` jumps to EOF once brace matching
    proves the block cannot close.
  - The PSI dump: it is iterative and walks the error messages in order.
  - `TestParserMatchesRustOnPathologicalInputs` compares these shapes with Rust.
- CLI: `check` treats a model path whose metadata cannot be read (for example
  `check /dev/null`) as missing, like Rust's `Path::exists()`.

## Differential testing

`go test ./...` runs the differential tests when the Rust binaries are built. Without them the
tests are skipped with the build command; `KTRS_REQUIRE_ORACLE=1` makes a missing binary fail
the test instead.

```sh
scripts/heavy.sh cargo build --release -p ktrs_oracle -p ktrs   # the oracle and the Rust CLI
cd go && go test ./... && go vet ./...
go run ./cmd/ktrsdiff tokens                  # per-file token diff on the vendored corpora
go run ./cmd/ktrsdiff trees                   # per-file tree diff
go run ./cmd/ktrsdiff mutants -n 50000 -seed 2  # error recovery on token-level mutants
go run ./cmd/ktrsdiff bench -iters 10         # Rust vs Go lexer and parser (uses default.pgo)
go test ./internal/syntax -fuzz FuzzParse -fuzztime 60s   # then go test ./internal/oracle replays the finds against Rust
go test ./internal/oracle -run '^$' -bench . -benchmem
```

- Corpus: `third_party/kotlin` (upstream test data) and `crates/ktrs_resolve/tests/everyday`,
  14,832 files and 15.0 MB. Set `KTRS_DIFF_CORPUS=dir1:dir2` to use other directories.
- Files are compared by FNV-1a digest of the dump (`ktrs-oracle digest`). For a file that
  differs, the harness reports the first differing dump line.
- `TestCLIMatchesRust` runs both binaries with 17 argument lists. It compares exit code, stdout
  (including the `--format json` document) and stderr byte for byte.
- `TestParserMatchesRustOnMutants` writes token-level mutants of corpus files and compares tokens
  and trees. A mutant has one to three edits: a token deleted, duplicated or swapped, or a
  grammar-breaking fragment inserted. It uses 3,000 mutants by default (`KTRS_MUTANTS`,
  `KTRS_MUTANT_SEED`). About 90% of the mutants have syntax errors, so this tests error recovery.
- `FuzzTokenize` and `FuzzParse` check invariants. Tokens cover the input in order. Every node is
  inside its parent. The leaves rebuild the text.
- `TestParserMatchesRustOnFuzzCorpus` replays the inputs these fuzzers found (Go's fuzz cache)
  through the Rust oracle, so the fuzzing is differential too.

## Measured (2026-11-30, Apple M6, 12 cores, 32 GB; single thread unless noted)

Rust release build (`lto = "fat"`, mimalloc), Go 1.27.4. One "pass" lexes or parses all 14,832
corpus files from memory.

| Measure | Rust | Go | Go/Rust |
|---|---|---|---|
| Lexer, time per pass | 22.3-24.1 ms (620-670 MB/s) | reused `Lexer`: 25.0-25.2 ms (~600 MB/s, 6.4 ns/token) | 1.05-1.10x |
| Lexer, fresh token arrays per file | 22.3-24.1 ms | 26.7-26.9 ms | 1.11-1.18x |
| Lexer, allocated per pass | 39.0 MB, 38,037 allocs | reused: 0 B, 0 allocs; fresh: 39.5 MB, 38,449 allocs | |
| Token streams identical | | 14,832/14,832 files | |
| Parser, time per pass (`ktrsdiff bench`, PGO) | 128.7-129.0 ms (117 MB/s) | reused `Parser`/`Tree`: 155.1-155.5 ms (97 MB/s); fresh per file: 220 ms | 1.21x (reused) |
| Parser, time per pass (`go test -bench`, no PGO) | | reused: 168-172 ms; fresh: 233-235 ms | 1.31-1.34x |
| Parser, allocated per pass | 1.59 GB, 406,349 allocs | reused: 2 KB, 258 allocs; fresh: 1.61 GB, 897,000 allocs | reused: 1/770 of the bytes |
| Parser, 12 threads (one parser per worker) | 23.7-24.0 ms, 1.59 GB allocated | 24.4-26.0 ms, 42 MB allocated | 1.02-1.10x |
| Trees identical | | 14,832/14,832 corpus files; 203,000 mutants on the final code (seed 1: 3,000; seeds 2, 3, 4, 7: 50,000 each; 90.5% with syntax errors); 1,111 fuzz inputs | |
| `ktrs-oracle bench parse` (one pass + load), whole process | 0.44 s, 51 MB max RSS | | |
| `ktrs lint` on the corpus, end to end (161 default rules, all cores) | 0.27-0.30 s wall, 1.3 s user, 370-394 MB max RSS | not ported yet | |

The end-to-end `ktrs check` baseline is the C4 row of docs/STATUS.md (8-clone detekt workload:
cold 2.14 s, 3.25 GB). That workload is not on this machine. Measure it again before phase 5 ends.

`go test -bench` reports B/op including the first pass's buffer growth (6.8 MB/op over 10 ops);
the steady state is the `ktrsdiff bench` column (2 KB per pass).

## Phase 2 result: parser

- `builder.go` (markers, rollback, whitespace binders, lazy reparse), `tree.go` (flat tree,
  PSI dump), `parser.go` (AbstractKotlinParsing), `kotlin_parsing.go` and
  `expression_parsing.go` are line-by-line ports. They keep the Rust function names in
  camelCase.
- The tree stores four pointer-free columns (kind, start, parent, subtree end), 14 bytes per
  node. Rust stores 10 bytes per node (16-bit relative parent and size, with side tables).
  `buildTree` writes into pre-sized columns. It walks the production list once and fuses
  `balanceWhiteSpaces` into that walk.
- Profile of the reused single-thread parse (pprof, focus `ParseInto`):

  | Share | Function |
  |---|---|
  | 15% | `buildTree` with the fused whitespace balancing |
  | 13% | lexer |
  | 9% | `mark`, `pushBack`, `newMarker`, `drop`: the production arena |
  | 8% | `at`/`atSlow`: soft-keyword remapping |
  | 7% | `refreshTT`, `joined`, `skipWS` |

  The rest is spread over the grammar functions. A macOS `sample` of the Rust oracle has the
  same shape (`mark` 10%, lexer 17%). The single-thread gap is code generation: fat-LTO inlining
  in Rust against Go's call overhead in a recursive-descent parser. Measured: PGO 5%, forced
  inlining (`-l=4`) 5%, bounds checks 3%.
- With one parser per worker on all cores, Go is within 2-10% of Rust and allocates 1/38 of the
  bytes. That parallel shape is the one `ktrs check` uses.

## Phase 3 (next): AST and navigation

1. Port `ast/`, `nav.rs`, `nav_ktlint.rs` on top of `Tree`, with the Rust unit tests.
2. Close the single-thread gap where it shows up in a profile of a full pipeline. Candidates:
   - a contiguous copy of the production list before `buildTree`;
   - the 10-byte compact tree layout of `tree.rs`, if memory per node matters at project scale.
