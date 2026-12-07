package harness

import (
	"testing"

	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/checkers"
	"github.com/agatan/kestrel/internal/resolve/resolver"
)

// The checker output recorded in a body phase is reused only by runs with settings it is valid
// for, whichever consumer runs first (review of Phase 12: a lint run with default settings
// before the type check made the type check reuse a missing opt-in).
func TestCheckerOutputReuseFollowsSettings(t *testing.T) {
	cp := callClasspath(t)[:1]
	src := "@RequiresOptIn\nannotation class Marker\n\n@Marker\nfun f() {}\n\nfun g() { f() }\n"
	optIn := &checkers.DiagnosticSettings{OptIn: []string{"Marker"}}
	optInErrors := func(ds []resolver.Diagnostic) int {
		n := 0
		for _, d := range ds {
			if d.Factory == "OPT_IN_USAGE_ERROR" {
				n++
			}
		}
		return n
	}
	for _, order := range [][]*checkers.DiagnosticSettings{
		{checkers.DefaultDiagnosticSettings, optIn, checkers.DefaultDiagnosticSettings},
		{optIn, checkers.DefaultDiagnosticSettings, optIn},
	} {
		p, err := buildModule(cp, []resolver.MemoryFile{{Name: "a.kt", Text: src}})
		if err != nil {
			t.Fatal(err)
		}
		resolver.RunHeaderPhasesSequential(p.Resolver)
		phase := body.CreatePhase(p.Resolver)
		if r := body.Run(phase, false); len(r.Failures) > 0 {
			t.Fatalf("body resolution: %v", r.Failures[0].Value)
		}
		file := p.Resolver.Sessions[0].Sources.Files[0].Id
		session, idx := phase.R.FileLoc(file)
		for i, settings := range order {
			in := checkers.FileInput{R: phase.R, Session: session, FileIdx: idx, Tree: p.Trees[file.Idx()], Bodies: checkers.PhaseBodies{P: phase, File: file}, Settings: settings}
			got := optInErrors(checkers.CheckFileSettingsIndependent(phase, in))
			want := 1
			if settings == optIn {
				want = 0
			}
			if got != want {
				t.Errorf("run %d (opt-in %v) after %d earlier runs: %d OPT_IN_USAGE_ERROR, want %d", i, settings.OptIn, i, got, want)
			}
		}
	}
}
