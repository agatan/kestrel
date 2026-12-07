package check

import (
	"cmp"
	"fmt"
	"io"
	"slices"
	"strconv"
	"strings"
	"sync/atomic"
	"time"
	"unicode/utf16"
	"unicode/utf8"

	"github.com/agatan/kestrel/internal/perfcount"
	"github.com/agatan/kestrel/internal/project"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/checkers"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

// DiagnosticSettingsOf is DiagnosticSettings::from_project.
func DiagnosticSettingsOf(s *project.LanguageSettings) *checkers.DiagnosticSettings {
	d := &checkers.DiagnosticSettings{WarningLevels: map[string]checkers.WarningLevel{}, AllWarningsAsErrors: s.AllWarningsAsErrors,
		SuppressWarnings: s.SuppressWarnings, ReportAllWarnings: s.ReportAllWarnings, OptIn: slices.Clone(s.OptIn)}
	for name, l := range s.WarningLevels {
		switch l {
		case project.WarningLevelError:
			d.WarningLevels[name] = checkers.WarningLevelError
		case project.WarningLevelWarning:
			d.WarningLevels[name] = checkers.WarningLevelWarning
		case project.WarningLevelDisabled:
			d.WarningLevels[name] = checkers.WarningLevelDisabled
		}
	}
	if s.CompilerVersion != nil {
		var parts []uint32
		for _, p := range strings.FieldsFunc(*s.CompilerVersion, func(r rune) bool { return r < '0' || r > '9' }) {
			if n, err := strconv.ParseUint(p, 10, 32); err == nil {
				parts = append(parts, uint32(n))
			}
		}
		if len(parts) >= 2 {
			v := checkers.CompilerVersion{Major: parts[0], Minor: parts[1]}
			if len(parts) >= 3 {
				v.Patch = parts[2]
			}
			d.CompilerVersion, d.HasCompilerVersion = v, true
		}
	}
	return d
}

// ReportedDiagnostic is a diagnostic as printed (cached with its session's report).
type ReportedDiagnostic struct {
	Path  string    `json:"path"`
	Range [2]uint32 `json:"range"`
	// Line is the printed line.
	Line string `json:"line"`
	// Fails: counts as a compilation error (exit code; -Werror makes warnings fail).
	Fails   bool   `json:"fails"`
	Factory string `json:"factory"`
	// Position is the 1-based line and column as printed (the column counts UTF-16 units).
	Position [2]uint32 `json:"position"`
	// Error is kotlinc's severity of the diagnostic.
	Error   bool   `json:"error"`
	Message string `json:"message"`
}

// SessionReport is what one session contributes to the type-check report, after kotlinc's
// per-compilation filtering (-nowarn/-Werror, no warnings next to errors, incomplete sessions).
type SessionReport struct {
	// Diagnostics are in report order within the session (before the sort by path and range).
	Diagnostics []ReportedDiagnostic `json:"diagnostics"`
	// Skipped counts the diagnostics not reported because the session is incomplete.
	Skipped int `json:"skipped"`
	// Failures are the rendered internal-error lines, in file order.
	Failures   []string `json:"failures"`
	Incomplete bool     `json:"incomplete"`
}

// lineCol is the 1-based line and column of the byte offset of text as kotlinc prints them:
// the column counts Java chars (UTF-16 code units) from the start of the line.
func lineCol(text []byte, offset int) (int, int) {
	before := text[:offset]
	line, start := 1, 0
	for i, b := range before {
		if b == '\n' {
			line++
			start = i + 1
		}
	}
	col := 0
	for rest := before[start:]; len(rest) > 0; {
		r, n := utf8.DecodeRune(rest)
		col += len(utf16.Encode([]rune{r}))
		rest = rest[n:]
	}
	return line, col + 1
}

// typeCheck resolves the sessions selected by analyze (over their dependencies): their reports
// by session index (nil for the others) and the resolution for the type-resolution lint (nil
// when no session is analyzed). An error is a failure of the analysis (reported).
func typeCheck(p *project.Project, jdk string, analyze []bool, parsed map[string]*syntax.Tree, keys map[string]Key, pl *pipelinedLint, evict bool, stderr io.Writer) ([]*SessionReport, *typedAnalysis, error) {
	n := len(p.Sessions)
	fresh := make([]*SessionReport, n)
	if !slices.Contains(analyze, true) {
		return fresh, nil, nil
	}
	t0 := time.Now()
	restricted, original := project.RestrictSessions(p, analyze)
	a, err := Load(restricted, parsed, keys, jdk)
	if err != nil {
		return nil, nil, err
	}
	classes := 0
	for _, s := range a.Resolver.Sessions {
		classes += s.Sources.ClassCount()
	}
	fmt.Fprintf(stderr, "%d sessions, %d files, %d source classes; parse+hir %v, index %v\n", len(restricted.Sessions), len(a.Files), classes, a.ParseAndBuild, a.Index)
	r := a.Resolver
	// Restricted session index -> whether its bodies are resolved and its diagnostics reported.
	analyzed := make([]bool, len(original))
	for i, o := range original {
		analyzed[i] = analyze[o]
	}
	t1 := time.Now()
	// The import checks of the analyzed files that read only fixed state (library and builtin
	// declarations, class existence: resolver.ImportsOfFixedState) run in the pipeline (W5a:
	// their library class builds no longer hold up STATUS); each file's run owns those
	// diagnostics, merged into the file's header-phase diagnostics in the sink's order; they
	// never reach the sink. The checks that read source declarations stay in the header phases,
	// so their visibility and renderings are the header phases'.
	var deferImports func(sema.SessionId) bool
	if pipelinedImportChecks {
		deferImports = func(s sema.SessionId) bool { return analyzed[s] }
	}
	h := resolver.RunHeaderPhasesDeferringImportChecks(r, deferImports)
	phase := body.CreatePhase(r)
	sessionOf := func(f sema.FileId) int { return a.Files[f.Idx()].Session }
	var files []sema.FileId
	for _, f := range a.Files {
		if analyzed[f.Session] {
			files = append(files, f.Id)
		}
	}
	settings := make([]*checkers.DiagnosticSettings, len(restricted.Sessions))
	for i, s := range restricted.Sessions {
		settings[i] = DiagnosticSettingsOf(&s.Settings)
	}
	// The checkers of a file run once its bodies and every file's implicit types are resolved
	// (body.RunPipelined), with the diagnostics of the header and STATUS phases, all reported by
	// then (the resolver's sink gets none later).
	var header []resolver.Diagnostic
	var pipeline *checkers.FilePipeline
	// view is the typed analysis the pipelined lint reads (the final one adds the failed files,
	// which the pipelined lint leaves to runLint).
	var view *typedAnalysis
	// importDiags are the import check diagnostics of each analyzed file, by file index.
	importDiags := make([][]resolver.Diagnostic, len(a.Files))
	b := body.RunPipelined(phase, func(s sema.SessionId) bool { return analyzed[s] }, func() {
		header = r.Sink.TakeSorted()
		var ds []resolver.Diagnostic
		for _, d := range header {
			if analyzed[sessionOf(d.File)] {
				ds = append(ds, d)
			}
		}
		pipeline = checkers.NewFilePipeline(phase, func(f sema.FileId) *syntax.Tree { return a.Files[f.Idx()].Tree }, files,
			func(s sema.SessionId) *checkers.DiagnosticSettings { return settings[s] }, ds)
		if pl != nil {
			view = newTypedAnalysis(a, phase, header, nil)
		}
	}, func(f sema.FileId) {
		fileHeader := pipeline.HeaderOf(f)
		if pipelinedImportChecks {
			session, idx := r.FileLoc(f)
			imports := resolver.CheckImportsPart(r, session, idx, resolver.ImportsOfFixedState)
			importDiags[f.Idx()] = imports
			fileHeader = resolver.SortDiagnostics(r, append(slices.Clone(fileHeader), imports...))
		}
		pipeline.CheckWithHeader(f, fileHeader)
		if pl != nil && !phase.FileFailed(f) {
			view.setHeader(f, fileHeader)
			pl.lintFile(view, f)
		}
		// Every consumer of the file's bodies in this run is done: release them.
		if evict && phase.TryEvict(f) {
			evictedFiles.Add(1)
		}
	})
	t2 := time.Now()
	if perfcount.On {
		body.ReportRetainedBodies(phase, stderr)
	}
	if err := perfcount.HeapSnapshot("body-end"); err != nil {
		fmt.Fprintf(stderr, "error: %v\n", err)
	}
	pl.done()
	for _, ds := range importDiags {
		header = append(header, ds...)
	}
	header = resolver.SortDiagnostics(r, header)
	// Body resolution reports its diagnostics with the bodies: a diagnostic on the shared sink
	// would have missed the pipeline.
	if late := r.Sink.TakeSorted(); len(late) != 0 {
		for _, d := range late {
			if analyzed[sessionOf(d.File)] {
				panic(fmt.Sprintf("check: %s reported on the resolver's sink during body resolution", d.Factory))
			}
		}
		r.Sink.ReportAll(header)
		r.Sink.ReportAll(late)
		header = r.Sink.TakeSorted()
	}
	ds := pipeline.Result()
	t3 := time.Now()
	fmt.Fprintf(stderr, "phases: imports %v, supertypes %v, sealed %v, types %v, import checks %v, status %v, implicit types %v, body %v, diagnostics %v; total %v\n",
		h.Imports, h.Supertypes, h.Sealed, h.Types, h.ImportChecks, b.Status, b.ImplicitTypes, b.BodyResolve, t3.Sub(t2), time.Since(t0))
	_ = t1
	incomplete := project.IncompleteSessions(restricted.Sessions)
	for _, path := range project.MissingBuildOutputs(restricted.Sessions) {
		fmt.Fprintf(stderr, "error: missing build output on a classpath: %s\n", path)
	}
	reports := sessionReports(a, ds, b.Failures, settings, incomplete)
	for i, rep := range reports {
		if analyzed[i] {
			fresh[original[i]] = rep
		}
	}
	return fresh, newTypedAnalysis(a, phase, header, b.Failures), nil
}

// pipelinedImportChecks: the import checks of the analyzed files run in the pipeline, not as a
// barrier of the header phases (tests compare both).
var pipelinedImportChecks = true

// evictedFiles counts the files whose bodies a type check released (tests).
var evictedFiles atomic.Int64

// sessionReports is what every session of a contributes to the report, like kotlinc's message
// collector per compilation.
func sessionReports(a *Analysis, ds []resolver.Diagnostic, failures []body.FileFailure, settings []*checkers.DiagnosticSettings, incomplete []bool) []*SessionReport {
	reports := make([]*SessionReport, len(incomplete))
	for i := range reports {
		reports[i] = &SessionReport{Incomplete: incomplete[i]}
	}
	type entry struct {
		d          *resolver.Diagnostic
		fails      bool
		start, end uint32
	}
	reported := make([][]entry, len(reports))
	for i := range ds {
		d := &ds[i]
		f := a.Files[d.File.Idx()]
		s := f.Session
		// Sessions whose classpath lacks the output of a compilation that was not exported
		// cannot resolve cleanly.
		if incomplete[s] {
			reports[s].Skipped++
			continue
		}
		// Severities and @Suppress were applied by the checker stage; -nowarn and -Werror are
		// applied here like the CLI's message collector.
		if !settings[s].IsReported(d.Severity) {
			continue
		}
		// Positioning strategies that differ in the project's compiler release.
		if start, end, ok := settings[s].Range(*d, f.Tree, resolver.ViewLightTree); ok {
			reported[s] = append(reported[s], entry{d, settings[s].FailsCompilation(d.Severity), start, end})
		}
	}
	for s, entries := range reported {
		// GroupingMessageCollector.flush: a compilation with errors reports only its errors
		// unless -Xreport-all-warnings is given.
		hasErrors := slices.ContainsFunc(entries, func(e entry) bool { return e.d.Severity == resolver.SeverityError })
		type printedKey struct {
			file       sema.FileId
			start, end uint32
			line       string
		}
		printed := map[printedKey]bool{}
		for _, e := range entries {
			d := e.d
			if d.Severity != resolver.SeverityError && hasErrors && !settings[s].ReportAllWarnings {
				continue
			}
			f := a.Files[d.File.Idx()]
			lineNo, col := lineCol(f.Tree.Text(), int(e.start))
			prefix := "w"
			if d.Severity == resolver.SeverityError {
				prefix = "e"
			}
			message := resolver.RenderMessageOrRaw(d.Factory, d.Args)
			line := fmt.Sprintf("%s: file://%s:%d:%d %s", prefix, f.Path, lineNo, col, message)
			// GroupingMessageCollector keeps messages in a LinkedHashMultimap: a message
			// repeated at one location prints once.
			k := printedKey{d.File, e.start, e.end, line}
			if printed[k] {
				continue
			}
			printed[k] = true
			reports[s].Diagnostics = append(reports[s].Diagnostics, ReportedDiagnostic{Path: f.Path, Range: [2]uint32{e.start, e.end}, Line: line, Fails: e.fails,
				Factory: d.Factory, Position: [2]uint32{uint32(lineNo), uint32(col)}, Error: d.Severity == resolver.SeverityError, Message: message})
		}
	}
	failures = slices.Clone(failures)
	slices.SortStableFunc(failures, func(x, y body.FileFailure) int { return cmp.Compare(x.File, y.File) })
	failures = slices.CompactFunc(failures, func(x, y body.FileFailure) bool { return x.File == y.File })
	for _, ff := range failures {
		f := a.Files[ff.File.Idx()]
		msg, _, _ := strings.Cut(fmt.Sprint(ff.Value), "\n")
		reports[f.Session].Failures = append(reports[f.Session].Failures, fmt.Sprintf("e: file://%s: internal error: %s", f.Path, msg))
	}
	return reports
}
