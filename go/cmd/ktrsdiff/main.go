// Command ktrsdiff compares the Go port with the Rust ktrs (the oracle) on a Kotlin corpus.
//
//	ktrsdiff tokens [dir...]                     token streams, file by file
//	ktrsdiff trees [dir...]                      PSI-style tree dumps, file by file
//	ktrsdiff ast [dir...]                        every no-argument AST accessor of every node
//	ktrsdiff nav [dir...]                        the navigation helpers for every node
//	ktrsdiff mutants [-n N] [-seed S] [dir...]   tokens, trees, AST and navigation of N token-level mutants
//	ktrsdiff bench [-iters N] [dir...]           single-threaded lexer and parser timing, Rust vs Go
//	ktrsdiff jvm-bench [-iters N] [-only rust|go] <root>...  full decode of every class of jars/jimages, Rust vs Go
//	ktrsdiff sema-bench [-iters N] [-n scripts] [-infer]  the type system (or inference) on random scripts, Rust vs Go
//	ktrsdiff java-bench [-iters N] [-sources list] <root>...  Java models of every class of the roots (or of the sources), Rust vs Go
//	ktrsdiff library-bench [-iters N] [<jar>...]  deserialized Kotlin library symbols (default jars: oracle.KotlinLibraryJars), Rust vs Go
//	ktrsdiff scope-bench [-iters N] [<root>...]   Java facade symbols and member scopes of every class of the roots, Rust vs Go
//	ktrsdiff header-bench [-step N] [-status] <stdlib> <jdk-image> <dir>...  header-phase diagnostics of every .kt file, Rust vs Go (wall time, one process each)
//	ktrsdiff dump <file>                         the Go tree dump of one file
//
// Without directories it uses the corpora vendored in the repository. The Rust binaries come
// from target/release (KTRS_ORACLE overrides the path of ktrs-oracle).
package main

import (
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"

	"github.com/agatan/ktrs/go/internal/oracle"
	"github.com/agatan/ktrs/go/internal/syntax"
)

func main() {
	code, err := run(os.Args[1:])
	if err != nil {
		fmt.Fprintln(os.Stderr, "error:", err)
		code = 2
	}
	os.Exit(code)
}

func corpus(dirs []string) (oracle.Corpus, error) {
	if len(dirs) == 0 {
		repo, err := oracle.RepoRoot()
		if err != nil {
			return oracle.Corpus{}, err
		}
		dirs = oracle.DefaultRoots(repo)
	}
	return oracle.Collect(dirs...)
}

func report(what string, ms []oracle.Mismatch, files int) int {
	for _, m := range ms {
		fmt.Println(m)
	}
	fmt.Printf("%s identical on %d/%d files\n", what, files-len(ms), files)
	if len(ms) > 0 {
		return 1
	}
	return 0
}

func run(args []string) (int, error) {
	if len(args) == 0 {
		return 2, fmt.Errorf("usage: ktrsdiff tokens|trees|mutants|bench|dump ...")
	}
	if args[0] == "dump" {
		if len(args) != 2 {
			return 2, fmt.Errorf("usage: ktrsdiff dump <file>")
		}
		src, err := os.ReadFile(args[1])
		if err != nil {
			return 2, err
		}
		var p syntax.Parser
		var t syntax.Tree
		if err := p.ParseInto(&t, src, syntax.EntryFor(args[1])); err != nil {
			return 2, fmt.Errorf("%s: %w", args[1], err)
		}
		_, err = os.Stdout.Write(t.AppendDebugDump(nil, filepath.Base(args[1])))
		return 0, err
	}
	if args[0] == "jvm-bench" {
		return jvmBench(args[1:])
	}
	if args[0] == "header-bench" {
		return headerBench(args[1:])
	}
	if args[0] == "scope-bench" {
		return scopeBench(args[1:])
	}
	if args[0] == "library-bench" {
		return libraryBench(args[1:])
	}
	if args[0] == "java-bench" {
		return javaBench(args[1:])
	}
	if args[0] == "sema-bench" {
		return semaBench(args[1:])
	}
	bin, err := oracle.Binary("KTRS_ORACLE", "ktrs-oracle")
	if err != nil {
		return 2, err
	}
	fs := flag.NewFlagSet(args[0], flag.ContinueOnError)
	iters := fs.Int("iters", 10, "bench: timed passes over the corpus")
	n := fs.Int("n", 10000, "mutants: number of mutants")
	seed := fs.Uint64("seed", 1, "mutants: random seed")
	if err := fs.Parse(args[1:]); err != nil {
		return 2, err
	}
	c, err := corpus(fs.Args())
	if err != nil {
		return 2, err
	}
	switch args[0] {
	case "tokens":
		ms, err := oracle.CompareTokens(bin, c.Files)
		if err != nil {
			return 2, err
		}
		return report("tokens", ms, len(c.Files)), nil
	case "trees":
		ms, err := oracle.CompareTrees(bin, c.Files)
		if err != nil {
			return 2, err
		}
		return report("trees", ms, len(c.Files)), nil
	case "ast":
		ms, err := oracle.CompareAST(bin, c.Files)
		if err != nil {
			return 2, err
		}
		return report("AST accessors", ms, len(c.Files)), nil
	case "nav":
		ms, err := oracle.CompareNav(bin, c.Files)
		if err != nil {
			return 2, err
		}
		return report("navigation", ms, len(c.Files)), nil
	case "mutants":
		dir, err := os.MkdirTemp("", "ktrs-mutants-*")
		if err != nil {
			return 2, err
		}
		defer os.RemoveAll(dir)
		files, err := oracle.WriteMutants(dir, c.Files, *n, *seed)
		if err != nil {
			return 2, err
		}
		withErrors := 0
		var p syntax.Parser
		var t syntax.Tree
		for _, f := range files {
			src, err := os.ReadFile(f)
			if err != nil {
				return 2, err
			}
			if err := p.ParseInto(&t, src, syntax.EntryFor(f)); err != nil {
				return 2, fmt.Errorf("%s: %w", f, err)
			}
			if t.ErrorCount() > 0 {
				withErrors++
			}
		}
		fmt.Printf("%d mutants (seed %d), %d with syntax errors\n", len(files), *seed, withErrors)
		code := 0
		for _, cmp := range []struct {
			what string
			f    func(string, []string) ([]oracle.Mismatch, error)
		}{{"tokens", oracle.CompareTokens}, {"trees", oracle.CompareTrees}, {"AST accessors", oracle.CompareAST}, {"navigation", oracle.CompareNav}} {
			ms, err := cmp.f(bin, files)
			if err != nil {
				return 2, err
			}
			code = max(code, report(cmp.what, ms, len(files)))
		}
		return code, nil
	case "bench":
		type row struct {
			name string
			r    oracle.BenchResult
		}
		var rows []row
		for _, what := range []string{"lex", "parse"} {
			r, err := oracle.RustBench(bin, what, c.Files, *iters)
			if err != nil {
				return 2, err
			}
			rows = append(rows, row{"rust " + what, r})
		}
		for _, mode := range []struct {
			name string
			m    oracle.LexMode
		}{{"go lex (fresh)", oracle.LexFresh}, {"go lex (reuse)", oracle.LexReuse}} {
			r, err := oracle.GoLexBench(c.Files, *iters, mode.m)
			if err != nil {
				return 2, err
			}
			rows = append(rows, row{mode.name, r})
		}
		for _, reuse := range []bool{false, true} {
			r, err := oracle.GoParseBench(c.Files, *iters, reuse)
			if err != nil {
				return 2, err
			}
			name := "go parse (fresh)"
			if reuse {
				name = "go parse (reuse)"
			}
			rows = append(rows, row{name, r})
		}
		if r, err := oracle.RustBench(bin, "parse-par", c.Files, *iters); err != nil {
			return 2, err
		} else {
			rows = append(rows, row{"rust parse (par)", r})
		}
		rustAST, err := oracle.RustBench(bin, "ast", c.Files, *iters)
		if err != nil {
			return 2, err
		}
		goAST, check, err := oracle.GoASTBench(c.Files, *iters)
		if err != nil {
			return 2, err
		}
		if rustCheck, err := oracle.RustBenchChecksum(bin, c.Files); err != nil {
			return 2, err
		} else if rustCheck != check {
			return 2, fmt.Errorf("AST walk checksums differ: rust %d, go %d", rustCheck, check)
		}
		rows = append(rows, row{"rust ast walk", rustAST}, row{"go ast walk", goAST})
		rustHIR, err := oracle.RustBench(bin, "hir", c.Files, *iters)
		if err != nil {
			return 2, err
		}
		goHIR, hirCheck, err := oracle.GoHIRBench(c.Files, *iters)
		if err != nil {
			return 2, err
		}
		if rustHIR.Check != hirCheck {
			return 2, fmt.Errorf("raw HIR node counts differ: rust %d, go %d", rustHIR.Check, hirCheck)
		}
		rows = append(rows, row{"rust raw HIR", rustHIR}, row{"go raw HIR", goHIR})
		r, workers, err := oracle.GoParseParallelBench(c.Files, *iters)
		if err != nil {
			return 2, err
		}
		rows = append(rows, row{fmt.Sprintf("go parse (par %d)", workers), r})
		fmt.Printf("corpus: %d files, %d bytes, %d tokens; %d timed passes, single thread except (par)\n", len(c.Files), rows[0].r.Bytes, rows[0].r.Tokens, *iters)
		fmt.Printf("%-20s %12s %9s %16s %12s\n", "", "ns/pass", "MB/s", "B/pass", "allocs/pass")
		for _, x := range rows {
			fmt.Printf("%-20s %12d %9.1f %16d %12d\n", x.name, x.r.NsPerIter, x.r.MBPerSec(), x.r.BytesPerIter, x.r.AllocsPerIter)
		}
		return 0, nil
	}
	return 2, fmt.Errorf("unknown command %q", args[0])
}

// jvmBench times `bench jvm` (open each root, read and fully decode every class file) in Rust
// and in Go; -only runs one side, for measuring its peak RSS with /usr/bin/time.
func jvmBench(args []string) (int, error) {
	fs := flag.NewFlagSet("jvm-bench", flag.ContinueOnError)
	iters := fs.Int("iters", 5, "timed passes over the roots")
	only := fs.String("only", "", "rust or go: run one side only")
	if err := fs.Parse(args); err != nil {
		return 2, err
	}
	roots := fs.Args()
	if len(roots) == 0 {
		return 2, fmt.Errorf("usage: ktrsdiff jvm-bench [-iters N] [-only rust|go] <root>...")
	}
	type row struct {
		name string
		r    oracle.JVMBenchResult
	}
	var rows []row
	if *only != "go" {
		bin, err := oracle.Binary("KTRS_ORACLE", "ktrs-oracle")
		if err != nil {
			return 2, err
		}
		r, err := oracle.RustJVMBench(bin, roots, *iters)
		if err != nil {
			return 2, err
		}
		rows = append(rows, row{"rust", r})
	}
	if *only != "rust" {
		for _, par := range []bool{false, true} {
			r, err := oracle.GoJVMBench(roots, *iters, par)
			if err != nil {
				return 2, err
			}
			name := "go"
			if par {
				name = fmt.Sprintf("go (par %d)", runtime.GOMAXPROCS(0))
			}
			rows = append(rows, row{name, r})
		}
	}
	for _, x := range rows[1:] {
		if x.r.ClassFiles != rows[0].r.ClassFiles || x.r.ClassBytes != rows[0].r.ClassBytes || x.r.KotlinClasses != rows[0].r.KotlinClasses || x.r.ResolvedNames != rows[0].r.ResolvedNames {
			return 2, fmt.Errorf("checksums differ: %s %+v, %s %+v", rows[0].name, rows[0].r, x.name, x.r)
		}
	}
	r0 := rows[0].r
	fmt.Printf("roots: %d, %d class files, %d bytes, %d Kotlin classes, %d resolved names; %d timed passes\n", len(roots), r0.ClassFiles, r0.ClassBytes, r0.KotlinClasses, r0.ResolvedNames, *iters)
	fmt.Printf("%-12s %14s %9s %16s %12s\n", "", "ns/pass", "MB/s", "B/pass", "allocs/pass")
	for _, x := range rows {
		fmt.Printf("%-12s %14d %9.1f %16d %12d\n", x.name, x.r.NsPerIter, x.r.MBPerSec(), x.r.BytesPerIter, x.r.AllocsPerIter)
	}
	return 0, nil
}

// semaBench times the type system scripts of TestSemaMatchesRust (generated, seed 1).
func semaBench(args []string) (int, error) {
	fs := flag.NewFlagSet("sema-bench", flag.ContinueOnError)
	iters := fs.Int("iters", 5, "timed passes over the scripts")
	n := fs.Int("n", 500, "number of scripts")
	infer := fs.Bool("infer", false, "inference scripts (TestInferenceMatchesRust, Kotlin 2.4 features) instead of type system scripts")
	if err := fs.Parse(args); err != nil {
		return 2, err
	}
	bin, err := oracle.Binary("KTRS_ORACLE", "ktrs-oracle")
	if err != nil {
		return 2, err
	}
	dir, err := os.MkdirTemp("", "ktrs-sema-bench-*")
	if err != nil {
		return 2, err
	}
	defer os.RemoveAll(dir)
	var files, scripts []string
	for i := range *n {
		s := oracle.GenerateSemaScript(1_000_003+uint64(i), 6, 40)
		if *infer {
			s = oracle.GenerateInferenceScript(1_000_003+uint64(i), 5, 30, "2.4")
		}
		f := filepath.Join(dir, fmt.Sprintf("s%d.sema", i))
		if err := os.WriteFile(f, []byte(s), 0o644); err != nil {
			return 2, err
		}
		files, scripts = append(files, f), append(scripts, s)
	}
	rust, err := oracle.RustSemaBench(bin, files, *iters)
	if err != nil {
		return 2, err
	}
	goR, err := oracle.GoSemaBench(scripts, *iters)
	if err != nil {
		return 2, err
	}
	if rust.Queries != goR.Queries {
		return 2, fmt.Errorf("query counts differ: rust %d, go %d", rust.Queries, goR.Queries)
	}
	fmt.Printf("%d scripts, %d queries; %d timed passes\n", rust.Scripts, rust.Queries, *iters)
	fmt.Printf("%-6s %14s %12s %16s %12s\n", "", "ns/pass", "ns/query", "B/pass", "allocs/pass")
	for _, x := range []struct {
		name string
		r    oracle.SemaBenchResult
	}{{"rust", rust}, {"go", goR}} {
		fmt.Printf("%-6s %14d %12d %16d %12d\n", x.name, x.r.NsPerIter, x.r.NsPerIter/int64(x.r.Queries), x.r.BytesPerIter, x.r.AllocsPerIter)
	}
	return 0, nil
}

func javaBench(args []string) (int, error) {
	fs := flag.NewFlagSet("java-bench", flag.ContinueOnError)
	iters := fs.Int("iters", 5, "timed passes (fresh sessions)")
	sourceList := fs.String("sources", "", "file listing Java sources (one path per line)")
	if err := fs.Parse(args); err != nil {
		return 2, err
	}
	roots := fs.Args()
	var sources []string
	if *sourceList != "" {
		b, err := os.ReadFile(*sourceList)
		if err != nil {
			return 2, err
		}
		for _, l := range strings.Split(string(b), "\n") {
			if l != "" {
				sources = append(sources, l)
			}
		}
	}
	bin, err := oracle.Binary("KTRS_ORACLE", "ktrs-oracle")
	if err != nil {
		return 2, err
	}
	dir, err := os.MkdirTemp("", "ktrs-java-bench-*")
	if err != nil {
		return 2, err
	}
	defer os.RemoveAll(dir)
	// With sources, their classes (the roots are the classpath); else every class of the roots.
	ids, err := oracle.JavaSourceClassIds(sources)
	if err != nil {
		return 2, err
	}
	if len(sources) == 0 {
		if ids, err = oracle.JavaClassIds(roots); err != nil {
			return 2, err
		}
	}
	_, ids = oracle.JavaDumpAll(oracle.JavaSession(roots, sources), ids) // with nested classes
	rust, err := oracle.RustJavaBench(bin, dir, roots, sources, ids, *iters)
	if err != nil {
		return 2, err
	}
	goR, err := oracle.GoJavaBench(roots, sources, ids, *iters)
	if err != nil {
		return 2, err
	}
	if rust.Found != goR.Found {
		return 2, fmt.Errorf("classes found differ: rust %d, go %d", rust.Found, goR.Found)
	}
	fmt.Printf("%d class ids, %d found (go: %d failed); %d timed passes\n", rust.Classes, rust.Found, goR.Errors, *iters)
	fmt.Printf("%-6s %14s %14s %12s %16s %12s\n", "", "cold ns", "ns/pass", "ns/class", "B/pass", "allocs/pass")
	for _, x := range []struct {
		name string
		r    oracle.JavaBenchResult
	}{{"rust", rust}, {"go", goR}} {
		fmt.Printf("%-6s %14d %14d %12d %16d %12d\n", x.name, x.r.ColdNs, x.r.NsPerIter, x.r.NsPerIter/int64(max(x.r.Found, 1)), x.r.BytesPerIter, x.r.AllocsPerIter)
	}
	return 0, nil
}

func libraryBench(args []string) (int, error) {
	fs := flag.NewFlagSet("library-bench", flag.ContinueOnError)
	iters := fs.Int("iters", 5, "timed passes (fresh classpaths and providers)")
	if err := fs.Parse(args); err != nil {
		return 2, err
	}
	jars := fs.Args()
	if len(jars) == 0 {
		jars = oracle.KotlinLibraryJars()
	}
	bin, err := oracle.Binary("KTRS_ORACLE", "ktrs-oracle")
	if err != nil {
		return 2, err
	}
	dir, err := os.MkdirTemp("", "ktrs-library-bench-*")
	if err != nil {
		return 2, err
	}
	defer os.RemoveAll(dir)
	queries, err := oracle.LibraryQueries(jars)
	if err != nil {
		return 2, err
	}
	fmt.Printf("%d jars, %d queries; %d timed passes\n", len(jars), len(queries), *iters)
	fmt.Printf("%-9s %10s %14s %14s %12s %16s %12s\n", "", "symbols", "cold ns", "ns/pass", "ns/symbol", "B/pass", "allocs/pass")
	for _, parallel := range []bool{false, true} {
		rust, err := oracle.RustLibraryBench(bin, dir, jars, queries, *iters, parallel)
		if err != nil {
			return 2, err
		}
		goR := oracle.GoLibraryBench(jars, queries, *iters, parallel)
		if rust.Found != goR.Found {
			return 2, fmt.Errorf("symbols found differ: rust %d, go %d", rust.Found, goR.Found)
		}
		suffix := ""
		if parallel {
			suffix = " par"
		}
		for _, x := range []struct {
			name string
			r    oracle.LibraryBenchResult
		}{{"rust" + suffix, rust}, {"go" + suffix, goR}} {
			fmt.Printf("%-9s %10d %14d %14d %12d %16d %12d\n", x.name, x.r.Found, x.r.ColdNs, x.r.NsPerIter, x.r.NsPerIter/int64(max(x.r.Found, 1)), x.r.BytesPerIter, x.r.AllocsPerIter)
		}
	}
	return 0, nil
}

func scopeBench(args []string) (int, error) {
	fs := flag.NewFlagSet("scope-bench", flag.ContinueOnError)
	iters := fs.Int("iters", 3, "timed passes (fresh sessions)")
	if err := fs.Parse(args); err != nil {
		return 2, err
	}
	roots := fs.Args()
	if len(roots) == 0 {
		return 2, fmt.Errorf("usage: ktrsdiff scope-bench [-iters N] <root>...")
	}
	bin, err := oracle.Binary("KTRS_ORACLE", "ktrs-oracle")
	if err != nil {
		return 2, err
	}
	dir, err := os.MkdirTemp("", "ktrs-scope-bench-*")
	if err != nil {
		return 2, err
	}
	defer os.RemoveAll(dir)
	queries, err := oracle.JavaSymbolQueries(roots)
	if err != nil {
		return 2, err
	}
	fmt.Printf("%d roots, %d queries; %d timed passes\n", len(roots), len(queries), *iters)
	fmt.Printf("%-20s %10s %14s %14s %16s %12s\n", "", "found", "cold ns", "ns/pass", "B/pass", "allocs/pass")
	for _, b := range []struct {
		what string
		load func(roots, queries []string) int
	}{{"java-symbols", oracle.JavaSymbolLoadAll}, {"member-scopes", oracle.MemberScopeLoadAll}} {
		rust, err := oracle.RustSessionBench(bin, dir, b.what, roots, queries, *iters)
		if err != nil {
			return 2, err
		}
		goR := oracle.GoSessionBench(b.load, roots, queries, *iters)
		if rust.Found != goR.Found {
			return 2, fmt.Errorf("%s: found differ: rust %d, go %d", b.what, rust.Found, goR.Found)
		}
		for _, x := range []struct {
			name string
			r    oracle.LibraryBenchResult
		}{{"rust " + b.what, rust}, {"go " + b.what, goR}} {
			fmt.Printf("%-20s %10d %14d %14d %16d %12d\n", x.name, x.r.Found, x.r.ColdNs, x.r.NsPerIter, x.r.BytesPerIter, x.r.AllocsPerIter)
		}
	}
	return 0, nil
}

func headerBench(args []string) (int, error) {
	fs := flag.NewFlagSet("header-bench", flag.ContinueOnError)
	step := fs.Int("step", 1, "take every step-th file")
	status := fs.Bool("status", false, "also run the STATUS phase (statuses dump)")
	if err := fs.Parse(args); err != nil {
		return 2, err
	}
	if fs.NArg() < 3 {
		return 2, fmt.Errorf("usage: ktrsdiff header-bench [-step N] [-status] <stdlib> <jdk-image> <dir>...")
	}
	cp := fs.Args()[:2]
	c, err := oracle.Collect(fs.Args()[2:]...)
	if err != nil {
		return 2, err
	}
	var files []string
	for i := 0; i < len(c.Files); i += *step {
		files = append(files, c.Files[i])
	}
	bin, err := oracle.Binary("KTRS_ORACLE", "ktrs-oracle")
	if err != nil {
		return 2, err
	}
	bench := oracle.HeaderBench
	if *status {
		bench = oracle.StatusBench
	}
	rust, gr, err := bench(bin, cp, files)
	if err != nil {
		return 2, err
	}
	fmt.Printf("%d files: rust %v, go %v (%.2fx)\n", len(files), rust, gr, float64(gr)/float64(rust))
	return 0, nil
}
