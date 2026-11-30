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
