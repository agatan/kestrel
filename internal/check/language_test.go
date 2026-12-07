package check

import (
	"testing"

	"github.com/agatan/kestrel/internal/project"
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

// R109: the JVM target of a compilation, from the compiler value or the Gradle enum name; none
// leaves it unknown (no INLINE_FROM_HIGHER_PLATFORM check).
func TestJvmTargetOfProject(t *testing.T) {
	for _, tc := range []struct {
		target *string
		want   uint16
	}{
		{nil, 0},
		{ptr("1.8"), 52},
		{ptr("JVM_1_8"), 52},
		{ptr("17"), 61},
		{ptr("JVM_21"), 65},
	} {
		s, err := LanguageVersionSettingsOf(&project.LanguageSettings{JvmTarget: tc.target})
		if err != nil {
			t.Fatal(err)
		}
		if s.JvmTargetMajor != tc.want {
			t.Errorf("%v: %d, want %d", tc.target, s.JvmTargetMajor, tc.want)
		}
	}
	if _, err := LanguageVersionSettingsOf(&project.LanguageSettings{JvmTarget: ptr("JVM_X")}); err == nil {
		t.Errorf("JVM_X: no error")
	}
}

func ptr(s string) *string { return &s }
