// Command ktrsdiff compares the Go port with the Rust ktrs (the oracle) on a Kotlin corpus.
//
//	ktrsdiff tokens [dir...]                      token streams, file by file
//	ktrsdiff bench [-iters N] [dir...]            single-threaded lexer timing, Rust vs Go
//
// Without directories it uses the corpora vendored in the repository. The Rust binaries come
// from target/release (KTRS_ORACLE overrides the path of ktrs-oracle).
package main

import (
	"flag"
	"fmt"
	"os"

	"github.com/agatan/ktrs/go/internal/oracle"
)

func main() {
	if err := run(os.Args[1:]); err != nil {
		fmt.Fprintln(os.Stderr, "error:", err)
		os.Exit(2)
	}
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

func run(args []string) error {
	if len(args) == 0 {
		return fmt.Errorf("usage: ktrsdiff tokens|bench [-iters N] [dir...]")
	}
	bin, err := oracle.Binary("KTRS_ORACLE", "ktrs-oracle")
	if err != nil {
		return err
	}
	switch args[0] {
	case "tokens":
		c, err := corpus(args[1:])
		if err != nil {
			return err
		}
		ms, err := oracle.CompareTokens(bin, c.Files)
		if err != nil {
			return err
		}
		for _, m := range ms {
			fmt.Println(m)
		}
		fmt.Printf("tokens identical on %d/%d files (%d bytes), %d non-UTF-8 files skipped\n",
			len(c.Files)-len(ms), len(c.Files), c.Bytes, len(c.Skipped))
		if len(ms) > 0 {
			os.Exit(1)
		}
		return nil
	case "bench":
		fs := flag.NewFlagSet("bench", flag.ContinueOnError)
		iters := fs.Int("iters", 10, "timed passes over the corpus")
		if err := fs.Parse(args[1:]); err != nil {
			return err
		}
		c, err := corpus(fs.Args())
		if err != nil {
			return err
		}
		rust, err := oracle.RustBench(bin, "lex", c.Files, *iters)
		if err != nil {
			return err
		}
		fresh, err := oracle.GoLexBench(c.Files, *iters, oracle.LexFresh)
		if err != nil {
			return err
		}
		reuse, err := oracle.GoLexBench(c.Files, *iters, oracle.LexReuse)
		if err != nil {
			return err
		}
		if rust.Tokens != fresh.Tokens {
			return fmt.Errorf("token counts differ: rust %d, go %d", rust.Tokens, fresh.Tokens)
		}
		fmt.Printf("corpus: %d files, %d bytes, %d tokens; %d timed passes, single thread\n", rust.Files, rust.Bytes, rust.Tokens, *iters)
		fmt.Printf("%-22s %12s %9s %10s %14s %12s\n", "lexer", "ns/pass", "MB/s", "ns/token", "B/pass", "allocs/pass")
		for _, row := range []struct {
			name string
			r    oracle.BenchResult
		}{{"rust tokenize", rust}, {"go Tokenize (fresh)", fresh}, {"go Lexer.Tokenize", reuse}} {
			fmt.Printf("%-22s %12d %9.1f %10.2f %14d %12d\n", row.name, row.r.NsPerIter, row.r.MBPerSec(),
				float64(row.r.NsPerIter)/float64(row.r.Tokens), row.r.BytesPerIter, row.r.AllocsPerIter)
		}
		fmt.Printf("go/rust time: fresh %.2fx, reuse %.2fx\n", float64(fresh.NsPerIter)/float64(rust.NsPerIter), float64(reuse.NsPerIter)/float64(rust.NsPerIter))
		return nil
	}
	return fmt.Errorf("unknown command %q", args[0])
}
