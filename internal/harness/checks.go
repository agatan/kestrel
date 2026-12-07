package harness

// The whole `kestrel check` pipeline of one file: the Go form of `kestrel-oracle checks`
// (crates/kestrel_oracle/src/body_dump.rs). Lines carry their origin (`c`: a checker, `p`: the
// other phases); the comparison keeps the checker lines of the ported checkers' factories.

import (
	"fmt"
	"os"
	"slices"
	"strings"

	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/checkers"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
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

// analyzeModule runs the analysis of `kestrel check` on a built project of one module: the header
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
		// As `kestrel check`: the checkers of a file run as soon as its bodies are resolved.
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
