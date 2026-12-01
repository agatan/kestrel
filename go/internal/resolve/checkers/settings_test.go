package checkers

import (
	"testing"

	"github.com/agatan/ktrs/go/internal/resolve/resolver"
)

// -Xwarning-level changes warnings only: an error factory keeps its severity at every level
// (kotlinc reports ERROR_SEVERITY_CHANGED and still reports the error).
func TestWarningLevels(t *testing.T) {
	s := &DiagnosticSettings{WarningLevels: map[string]WarningLevel{
		"USELESS_CAST":       WarningLevelError,
		"REDUNDANT_NULLABLE": WarningLevelWarning,
		"USELESS_ELVIS":      WarningLevelDisabled,
		"UNSAFE_CALL":        WarningLevelDisabled,
		"NO_SUCH_THING":      WarningLevelError,
	}}
	for _, c := range []struct {
		name    string
		want    resolver.Severity
		enabled bool
	}{
		{"USELESS_CAST", resolver.SeverityError, true},
		{"REDUNDANT_NULLABLE", resolver.SeverityFixedWarning, true},
		{"USELESS_ELVIS", 0, false},
		{"SENSELESS_COMPARISON", resolver.SeverityWarning, true},
		{"UNSAFE_CALL", resolver.SeverityError, true},
	} {
		got, enabled := s.EffectiveSeverity(resolver.FactoryNamed(c.name))
		if got != c.want || enabled != c.enabled {
			t.Errorf("%s: got (%v, %v), want (%v, %v)", c.name, got, enabled, c.want, c.enabled)
		}
	}
	for _, level := range []WarningLevel{WarningLevelWarning, WarningLevelError} {
		s.WarningLevels["UNSAFE_CALL"] = level
		if got, ok := s.EffectiveSeverity(resolver.FactoryNamed("UNSAFE_CALL")); got != resolver.SeverityError || !ok {
			t.Errorf("UNSAFE_CALL at level %v: got (%v, %v), want an error", level, got, ok)
		}
	}
	problems := s.CheckSettings()
	want := []SettingsProblem{
		{"MISSING_DIAGNOSTIC_NAME", `Warning with name "NO_SUCH_THING" does not exist`},
		{"ERROR_SEVERITY_CHANGED", `Diagnostic "UNSAFE_CALL" is an error. Changing the severity of errors is prohibited`},
	}
	if len(problems) != len(want) || problems[0] != want[0] || problems[1] != want[1] {
		t.Errorf("CheckSettings = %v, want %v", problems, want)
	}
}

// A checker run is settings-dependent only when a setting changed a branch from what the
// default settings take: its output is then not reusable by the default-settings lint view.
func TestSettingsDependence(t *testing.T) {
	cases := []struct {
		name     string
		settings DiagnosticSettings
		run      func(*DiagnosticSettings)
		want     bool
	}{
		{"ported compiler", DiagnosticSettings{}, func(s *DiagnosticSettings) { s.CompilerBefore(2, 4, 20) }, false},
		{"same branch on an older compiler", DiagnosticSettings{CompilerVersion: CompilerVersion{2, 4, 0}, HasCompilerVersion: true}, func(s *DiagnosticSettings) { s.CompilerBefore(2, 3, 0) }, false},
		{"other branch on an older compiler", DiagnosticSettings{CompilerVersion: CompilerVersion{2, 4, 0}, HasCompilerVersion: true}, func(s *DiagnosticSettings) { s.CompilerBefore(2, 4, 20) }, true},
		{"marker not opted in", DiagnosticSettings{OptIn: []string{"a.B"}}, func(s *DiagnosticSettings) { s.OptedIn("a.C") }, false},
		{"marker opted in", DiagnosticSettings{OptIn: []string{"a.B"}}, func(s *DiagnosticSettings) { s.OptedIn("a.B") }, true},
	}
	for _, c := range cases {
		dependent := false
		s := c.settings.observingDependence(&dependent)
		c.run(s)
		if dependent != c.want {
			t.Errorf("%s: dependent = %v, want %v", c.name, dependent, c.want)
		}
	}
}
