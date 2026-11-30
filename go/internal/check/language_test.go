package check

import (
	"testing"

	"github.com/agatan/ktrs/go/internal/project"
)

// kotlinc 2.4.21 enables UnnamedLocalVariables with a return value checker that is not
// disabled (CommonCompilerArgumentsConfigurator); -XXLanguage still overrides it.
func TestReturnValueCheckerEnablesUnnamedLocalVariables(t *testing.T) {
	for _, tc := range []struct {
		mode     string
		toggles  []project.FeatureToggle
		want, ok bool
	}{
		{"check", nil, true, true},
		{"full", nil, true, true},
		{"disable", nil, false, false},
		{"check", []project.FeatureToggle{{Name: "UnnamedLocalVariables", On: false}}, false, true},
	} {
		mode := tc.mode
		s, err := LanguageVersionSettingsOf(&project.LanguageSettings{ReturnValueChecker: &mode, LanguageFeatures: tc.toggles})
		if err != nil {
			t.Fatal(err)
		}
		got, ok := s.ExplicitFeatures["UnnamedLocalVariables"]
		if got != tc.want || ok != tc.ok {
			t.Errorf("%s %v: %v %v, want %v %v", tc.mode, tc.toggles, got, ok, tc.want, tc.ok)
		}
	}
}
