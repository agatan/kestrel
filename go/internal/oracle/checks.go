package oracle

// The whole `ktrs check` pipeline of one file: the Go form of `ktrs-oracle checks`
// (crates/ktrs_oracle/src/body_dump.rs). Lines carry their origin (`c`: a checker, `p`: the
// other phases); the comparison keeps the checker lines of the ported checkers' factories.

import (
	"fmt"
	"os"
	"runtime"
	"slices"
	"strings"
	"time"

	"github.com/agatan/ktrs/go/internal/jvm/metadata"
	"github.com/agatan/ktrs/go/internal/resolve/body"
	"github.com/agatan/ktrs/go/internal/resolve/checkers"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
	"github.com/agatan/ktrs/go/internal/syntax"
)

type diagnosticKey struct {
	node        sema.Src
	factory     string
	args        string
	positioning string
}

func keyOf(d resolver.Diagnostic) diagnosticKey {
	return diagnosticKey{d.Source.Src, d.Factory, strings.Join(d.Args, "\x00"), dumpPositioning(d.Positioning)}
}

func checkLines(p *resolver.MemoryProject) (lines []string, panicked any) {
	defer func() {
		if v := recover(); v != nil {
			panicked = v
		}
	}()
	resolver.RunHeaderPhasesSequential(p.Resolver)
	phase := body.CreatePhase(p.Resolver)
	if t := body.Run(phase, false); len(t.Failures) > 0 {
		return nil, t.Failures[0]
	}
	file := p.Resolver.Sessions[0].Sources.Files[0].Id
	tree := p.Trees[file.Idx()]
	ds := p.Resolver.Sink.TakeSorted()
	ds = append(ds, body.CollectDiagnostics(phase, []sema.FileId{file})...)
	in := checkers.FileInput{R: p.Resolver, Session: 0, FileIdx: 0, Tree: tree, Bodies: checkers.PhaseBodies{P: phase, File: file}}
	fromCheckers := map[diagnosticKey]int{}
	for _, d := range checkers.CheckFileCheckersOnly(in, checkers.JVM) {
		fromCheckers[keyOf(d)]++
		ds = append(ds, d)
	}
	ds = append(ds, phase.CfaDiagnostics(file)...)
	ds = append(ds, checkers.SyntaxErrors(file, tree)...)
	for _, d := range checkers.FinishFile(in, ds) {
		origin := "p"
		if k := keyOf(d); fromCheckers[k] > 0 {
			fromCheckers[k]--
			origin = "c"
		}
		rng := "- -"
		if s, e, ok := d.Range(tree); ok {
			rng = fmt.Sprintf("%d %d", s, e)
		}
		args := make([]string, len(d.Args))
		for i, a := range d.Args {
			args[i] = escapeArg(a)
		}
		lines = append(lines, fmt.Sprintf("%s %s %s %s [%s]\n", origin, d.Factory, rng, severityNames[d.Severity], strings.Join(args, "|")))
	}
	slices.Sort(lines)
	return lines, nil
}

// ChecksOf renders the final diagnostics of one file as a single-file module.
func ChecksOf(classpath []string, file string) (string, error) {
	text, err := os.ReadFile(file)
	if err != nil {
		return "", err
	}
	var b strings.Builder
	b.WriteString("== " + file + "\n")
	m := resolver.MemoryModule{Name: "m", Files: []resolver.MemoryFile{{Name: file, Text: string(text)}}, Language: resolver.DefaultLanguageVersionSettings()}
	p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, classpath, resolver.HarnessOptions{Compiler: metadata.RustOracle, ParserRustOracleCompat: true})
	if err != nil {
		return "", fmt.Errorf("%s: %w", file, err)
	}
	lines, v := checkLines(p)
	if v != nil {
		b.WriteString("panic\n")
		return b.String(), &BodyPanic{File: file, Value: v}
	}
	for _, l := range lines {
		b.WriteString(l)
	}
	return b.String(), nil
}

// keepComparedChecks keeps the header lines, the lines of the other phases and the checker
// lines of the ported checkers' factories, without their origin.
func keepComparedChecks(dump string) string {
	var b strings.Builder
	for _, l := range strings.SplitAfter(dump, "\n") {
		switch {
		case l == "":
		case strings.HasPrefix(l, "== ") || l == "panic\n":
			b.WriteString(l)
		case strings.HasPrefix(l, "p "):
			b.WriteString(l[2:])
		case strings.HasPrefix(l, "c "):
			f, _, _ := strings.Cut(l[2:], " ")
			if slices.Contains(checkers.PortedFactories, f) {
				b.WriteString(l[2:])
			}
		}
	}
	return b.String()
}

// CompareChecks dumps the files in Go and in the Rust oracle: the number of blocks, the
// mismatching blocks (Go, Rust), the Go panics and the time of each side.
func CompareChecks(oracle, dir string, classpath, files []string) (int, map[string][2]string, []*BodyPanic, [2]time.Duration, error) {
	var times [2]time.Duration
	var b strings.Builder
	var panics []*BodyPanic
	t0 := time.Now()
	for _, f := range files {
		s, err := ChecksOf(classpath, f)
		if p, ok := err.(*BodyPanic); ok {
			panics = append(panics, p)
		} else if err != nil {
			return 0, nil, nil, times, err
		}
		b.WriteString(s)
	}
	times[0] = time.Since(t0)
	cp, err := writeLines(dir, "checks-classpath.txt", classpath)
	if err != nil {
		return 0, nil, nil, times, err
	}
	fl, err := writeLines(dir, "checks-files.txt", files)
	if err != nil {
		return 0, nil, nil, times, err
	}
	t1 := time.Now()
	out, err := run(oracle, "checks", cp, fl)
	if err != nil {
		return 0, nil, nil, times, fmt.Errorf("checks: %w", err)
	}
	times[1] = time.Since(t1)
	// Arena ids in rendered error types (Uninferred type ... TypeVarId(n)) differ between the
	// ports: normalized like the bodies dump.
	goBlocks := splitLibraryDump(normalizeBodies(keepComparedChecks(b.String())))
	rust := splitLibraryDump(normalizeBodies(keepComparedChecks(normalizeRustHeaderDump(string(out)))))
	bad := map[string][2]string{}
	for k, g := range goBlocks {
		r := rust[k]
		// The Rust port panics on a few inputs Go resolves (R17): not compared.
		if strings.HasSuffix(r, "\npanic\n") && !strings.HasSuffix(g, "\npanic\n") {
			continue
		}
		if r != g {
			bad[k] = [2]string{g, r}
		}
	}
	for k, r := range rust {
		if _, ok := goBlocks[k]; !ok {
			bad[k] = [2]string{"", r}
		}
	}
	return len(goBlocks), bad, panics, times, nil
}

// ChecksBench times the checker stage of `ktrs check` over files as one module: per iteration a
// fresh project resolved through BODY_RESOLVE (parallel, not timed), then CheckFiles (the ported
// JVM checkers, @Suppress and severities over all files in parallel) and, on another fresh
// project, FinishFiles alone. It returns the time per iteration of each and the number of
// diagnostics of the last check.
func ChecksBench(classpath, files []string, iters int) (check, finish time.Duration, count int, err error) {
	var mf []resolver.MemoryFile
	for _, f := range files {
		text, err := os.ReadFile(f)
		if err != nil {
			return 0, 0, 0, err
		}
		mf = append(mf, resolver.MemoryFile{Name: f, Text: string(text)})
	}
	var totals [2]time.Duration
	for i := 0; i < iters; i++ {
		for mode := range totals {
			m := resolver.MemoryModule{Name: "m", Files: mf, Language: resolver.DefaultLanguageVersionSettings()}
			p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, classpath, resolver.HarnessOptions{Compiler: metadata.RustOracle, ParserRustOracleCompat: true})
			if err != nil {
				return 0, 0, 0, err
			}
			resolver.RunHeaderPhasesSequential(p.Resolver)
			phase := body.CreatePhase(p.Resolver)
			if t := body.Run(phase, true); len(t.Failures) > 0 {
				return 0, 0, 0, fmt.Errorf("body resolution: %v", t.Failures[0].Value)
			}
			var ids []sema.FileId
			for _, f := range p.Resolver.Sessions[0].Sources.Files {
				ids = append(ids, f.Id)
			}
			ds := p.Resolver.Sink.TakeSorted()
			ds = append(ds, body.CollectDiagnostics(phase, ids)...)
			tree := func(f sema.FileId) *syntax.Tree { return p.Trees[f.Idx()] }
			settings := func(sema.SessionId) *checkers.DiagnosticSettings { return checkers.DefaultDiagnosticSettings }
			// The garbage of the setup is not the checker stage's.
			runtime.GC()
			t := time.Now()
			if mode == 0 {
				count = len(checkers.CheckFiles(phase, tree, ids, settings, ds))
			} else {
				checkers.FinishFiles(phase, tree, ids, settings, ds)
			}
			totals[mode] += time.Since(t)
		}
	}
	n := time.Duration(max(iters, 1))
	return totals[0] / n, totals[1] / n, count, nil
}

// analyzeModule runs the analysis of `ktrs check` on a built project of one module: the header
// phases, STATUS / IMPLICIT_TYPES / BODY_RESOLVE and the checker stage, in parallel or
// sequentially (the caller sets GOMAXPROCS to 1 for a single thread).
func analyzeModule(p *resolver.MemoryProject, parallel bool) ([]resolver.Diagnostic, error) {
	settings := func(sema.SessionId) *checkers.DiagnosticSettings { return checkers.DefaultDiagnosticSettings }
	tree := func(f sema.FileId) *syntax.Tree { return p.Trees[f.Idx()] }
	if parallel {
		resolver.RunHeaderPhases(p.Resolver)
	} else {
		resolver.RunHeaderPhasesSequential(p.Resolver)
	}
	phase := body.CreatePhase(p.Resolver)
	var ids []sema.FileId
	for _, f := range p.Resolver.Sessions[0].Sources.Files {
		ids = append(ids, f.Id)
	}
	if parallel {
		// As `ktrs check`: the checkers of a file run as soon as its bodies are resolved.
		var pipeline *checkers.FilePipeline
		r := body.RunPipelined(phase, func(sema.SessionId) bool { return true }, func() {
			pipeline = checkers.NewFilePipeline(phase, tree, ids, settings, p.Resolver.Sink.TakeSorted())
		}, func(f sema.FileId) { pipeline.Check(f) })
		if len(r.Failures) > 0 {
			return nil, fmt.Errorf("body resolution: %v", r.Failures[0].Value)
		}
		if late := p.Resolver.Sink.TakeSorted(); len(late) > 0 {
			return nil, fmt.Errorf("%s reported on the resolver's sink during body resolution", late[0].Factory)
		}
		return pipeline.Result(), nil
	}
	if r := body.Run(phase, parallel); len(r.Failures) > 0 {
		return nil, fmt.Errorf("body resolution: %v", r.Failures[0].Value)
	}
	ds := p.Resolver.Sink.TakeSorted()
	ds = append(ds, body.CollectDiagnostics(phase, ids)...)
	return checkers.CheckFiles(phase, tree, ids, settings, ds), nil
}

// buildModule builds a project of one module from files.
func buildModule(classpath []string, files []resolver.MemoryFile) (*resolver.MemoryProject, error) {
	m := resolver.MemoryModule{Name: "m", Files: files, Language: resolver.DefaultLanguageVersionSettings()}
	return resolver.BuildMemoryProject([]resolver.MemoryModule{m}, classpath, resolver.HarnessOptions{Compiler: metadata.RustOracle, ParserRustOracleCompat: true})
}

// readMemoryFiles reads the files for a MemoryModule.
func readMemoryFiles(files []string) ([]resolver.MemoryFile, error) {
	var mf []resolver.MemoryFile
	for _, f := range files {
		text, err := os.ReadFile(f)
		if err != nil {
			return nil, err
		}
		mf = append(mf, resolver.MemoryFile{Name: f, Text: string(text)})
	}
	return mf, nil
}

// PipelineBench times the analysis of `ktrs check` on the files as one module, like
// `ktrs-oracle bench pipeline`: per iteration a fresh project (built untimed), then
// analyzeModule. parallel false runs the sequential header phases and bodies; the caller sets
// GOMAXPROCS to 1 for a single thread.
func PipelineBench(classpath, files []string, iters int, parallel bool) (time.Duration, int, error) {
	mf, err := readMemoryFiles(files)
	if err != nil {
		return 0, 0, err
	}
	var total time.Duration
	count := 0
	for i := 0; i < iters; i++ {
		p, err := buildModule(classpath, mf)
		if err != nil {
			return 0, 0, err
		}
		// The garbage of the setup is not the pipeline's.
		runtime.GC()
		t := time.Now()
		ds, err := analyzeModule(p, parallel)
		if err != nil {
			return 0, 0, err
		}
		total += time.Since(t)
		count = len(ds)
	}
	return total / time.Duration(max(iters, 1)), count, nil
}
