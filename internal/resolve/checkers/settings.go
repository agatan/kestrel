package checkers

// Warning-related compiler arguments: port of DiagnosticSettings of
// crates/kestrel_resolve/src/checkers/factory.rs (AbstractKtDiagnosticFactory.getEffectiveSeverity,
// FirSuppressedDiagnosticsCheckers and the reporting rules of kotlinc's CLI).

import (
	"fmt"
	"slices"
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/syntax"
)

// WarningLevel is a level of -Xwarning-level=NAME:level.
type WarningLevel uint8

const (
	WarningLevelError WarningLevel = iota
	WarningLevelWarning
	WarningLevelDisabled
)

// CompilerVersion is a Kotlin compiler release (major, minor, patch).
type CompilerVersion struct{ Major, Minor, Patch uint32 }

func (v CompilerVersion) less(o CompilerVersion) bool {
	if v.Major != o.Major {
		return v.Major < o.Major
	}
	if v.Minor != o.Minor {
		return v.Minor < o.Minor
	}
	return v.Patch < o.Patch
}

// PortedCompiler is the compiler release kestrel ports (DiagnosticSettings.CompilerVersion unset).
var PortedCompiler = CompilerVersion{2, 4, 21}

// ParseCompilerVersion reads `major.minor[.patch][-suffix]` (false: not a version).
func ParseCompilerVersion(v string) (CompilerVersion, bool) {
	parts := strings.FieldsFunc(v, func(c rune) bool { return c < '0' || c > '9' })
	var n []uint32
	for _, p := range parts {
		x, err := strconv.ParseUint(p, 10, 32)
		if err == nil {
			n = append(n, uint32(x))
		}
	}
	if len(n) < 2 {
		return CompilerVersion{}, false
	}
	out := CompilerVersion{Major: n[0], Minor: n[1]}
	if len(n) > 2 {
		out.Patch = n[2]
	}
	return out, true
}

// DiagnosticSettings are -Xwarning-level, -Werror, -nowarn, -Xreport-all-warnings,
// -Xdont-warn-on-error-suppression, -opt-in and the project's compiler release.
type DiagnosticSettings struct {
	// WarningLevels is AnalysisFlags.warningLevels.
	WarningLevels map[string]WarningLevel
	// AllWarningsAsErrors is -Werror: compilation fails when a (non-fixed) warning is reported.
	AllWarningsAsErrors bool
	// SuppressWarnings is -nowarn: warnings are not reported.
	SuppressWarnings bool
	// ReportAllWarnings is -Xreport-all-warnings: warnings are reported although the compilation
	// has errors (GroupingMessageCollector.flush).
	ReportAllWarnings bool
	// DontWarnOnErrorSuppression is AnalysisFlags.dontWarnOnErrorSuppression.
	DontWarnOnErrorSuppression bool
	// OptIn is -opt-in=fq.Name (AnalysisFlags.optIn).
	OptIn []string
	// CompilerVersion is the compiler the project builds with, for behavior that changed
	// between releases without a language feature (HasCompilerVersion false: the ported one).
	CompilerVersion    CompilerVersion
	HasCompilerVersion bool
	// dependent, when set, records that a checker run took a branch the default settings would
	// not have taken (see observingDependence).
	dependent *bool
}

// observingDependence is a copy of s for one checker run that records into dependent whether
// the run took a settings-dependent branch (port of observe_settings_dependence).
func (s *DiagnosticSettings) observingDependence(dependent *bool) *DiagnosticSettings {
	c := *s
	c.dependent = dependent
	return &c
}

func (s *DiagnosticSettings) markDependent() {
	if s.dependent != nil {
		*s.dependent = true
	}
}

// checkerKey identifies everything a checker run reads of the settings: the compiler release
// (CompilerBefore) and the -opt-in markers as a set (OptedIn). Runs with equal keys report the
// same diagnostics.
func (s *DiagnosticSettings) checkerKey() string {
	v := s.compiler()
	var b strings.Builder
	fmt.Fprintf(&b, "%d.%d.%d", v.Major, v.Minor, v.Patch)
	optIn := slices.Clone(s.OptIn)
	slices.Sort(optIn)
	for _, m := range slices.Compact(optIn) {
		b.WriteByte(0)
		b.WriteString(m)
	}
	return b.String()
}

// OptedIn: -opt-in names marker (the default settings opt in to nothing).
func (s *DiagnosticSettings) OptedIn(marker string) bool {
	if slices.Contains(s.OptIn, marker) {
		s.markDependent()
		return true
	}
	return false
}

// DefaultDiagnosticSettings are the settings without compiler arguments.
var DefaultDiagnosticSettings = &DiagnosticSettings{}

func (s *DiagnosticSettings) compiler() CompilerVersion {
	if s.HasCompilerVersion {
		return s.CompilerVersion
	}
	return PortedCompiler
}

// CompilerBefore: the project's compiler is older than major.minor.patch.
func (s *DiagnosticSettings) CompilerBefore(major, minor, patch uint32) bool {
	release := CompilerVersion{major, minor, patch}
	before := s.compiler().less(release)
	if before != PortedCompiler.less(release) {
		s.markDependent()
	}
	return before
}

// PositioningOverride is the positioning of factory in the project's compiler when it differs
// from the ported one (FirErrors of that release; checked against v2.3.21, v2.4.0, v2.4.20).
func (s *DiagnosticSettings) PositioningOverride(factory string) (resolver.Positioning, bool) {
	strategy := func(st resolver.Strategy) resolver.Positioning {
		return resolver.Positioning{Kind: resolver.PositionStrategy, Strategy: st}
	}
	switch factory {
	case "NO_VALUE_FOR_PARAMETER":
		if s.CompilerBefore(2, 4, 20) {
			return strategy(resolver.StrategyValueArguments), true
		}
	case "NONE_APPLICABLE":
		if s.CompilerBefore(2, 4, 20) {
			return resolver.Position(resolver.PositionReferenceByQualified), true
		}
	case "CONTEXT_PARAMETERS_WITH_BACKING_FIELD":
		if s.CompilerBefore(2, 4, 0) {
			return strategy(resolver.StrategyDefault), true
		}
	case "EXPLICIT_TYPE_ARGUMENTS_IN_PROPERTY_ACCESS":
		if s.CompilerBefore(2, 4, 0) {
			return resolver.Position(resolver.PositionReferencedNameByQualified), true
		}
	case "ASSIGNMENT_TYPE_MISMATCH":
		if s.CompilerBefore(2, 5, 0) {
			return strategy(resolver.StrategyOperator), true
		}
	case "INITIALIZER_TYPE_MISMATCH", "FIELD_INITIALIZER_TYPE_MISMATCH":
		// The strategy itself changed: VARIABLE_INITIALIZER marks the `=` before 2.5.
		if s.CompilerBefore(2, 5, 0) {
			return resolver.Position(resolver.PositionEqOrLastChild), true
		}
	}
	return resolver.Positioning{}, false
}

// Range is the range d is reported at by the project's compiler (PositioningOverride applied)
// on the given view (ViewLightTree: where kotlinc's CLI reports; false: no valid range).
// AdditionalRanges are the ranges past the first (resolver.Diagnostic.AdditionalRangesIn).
func (s *DiagnosticSettings) AdditionalRanges(d resolver.Diagnostic, tree *syntax.Tree, view resolver.TreeView) [][2]uint32 {
	if p, ok := s.PositioningOverride(d.Factory); ok {
		d.Positioning = p
	}
	return d.AdditionalRangesIn(tree, view)
}

func (s *DiagnosticSettings) Range(d resolver.Diagnostic, tree *syntax.Tree, view resolver.TreeView) (uint32, uint32, bool) {
	if p, ok := s.PositioningOverride(d.Factory); ok {
		d.Positioning = p
	}
	return d.RangeIn(tree, view)
}

// EffectiveSeverity is AbstractKtDiagnosticFactory.getEffectiveSeverity (false: disabled). The
// level of an error factory is ignored: changing the severity of errors is prohibited
// (ERROR_SEVERITY_CHANGED, CheckSettings), so `-Xwarning-level=UNSAFE_CALL:disabled` keeps
// UNSAFE_CALL an error.
func (s *DiagnosticSettings) EffectiveSeverity(f *resolver.Factory) (resolver.Severity, bool) {
	if l, ok := s.WarningLevels[f.Name]; ok && f.Severity != resolver.FactoryError {
		switch l {
		case WarningLevelError:
			return resolver.SeverityError, true
		case WarningLevelWarning:
			return resolver.SeverityFixedWarning, true
		case WarningLevelDisabled:
			return 0, false
		}
	}
	return f.DefaultSeverity(), true
}

// IsReported: the CLI prints a diagnostic of this effective severity (-nowarn).
func (s *DiagnosticSettings) IsReported(severity resolver.Severity) bool {
	return !(s.SuppressWarnings && (severity == resolver.SeverityWarning || severity == resolver.SeverityFixedWarning))
}

// FailsCompilation: a reported diagnostic of this severity fails the compilation (-Werror
// turns regular warnings into failures; fixed warnings never fail).
func (s *DiagnosticSettings) FailsCompilation(severity resolver.Severity) bool {
	switch severity {
	case resolver.SeverityError:
		return true
	case resolver.SeverityWarning:
		return s.AllWarningsAsErrors
	}
	return false
}

// SettingsProblem is a CliFrontendDiagnostics problem of the settings.
type SettingsProblem struct{ Factory, Message string }

// CheckSettings is FirSuppressedDiagnosticsCheckers: problems with -Xwarning-level names,
// sorted by name.
func (s *DiagnosticSettings) CheckSettings() []SettingsProblem {
	names := make([]string, 0, len(s.WarningLevels))
	for n := range s.WarningLevels {
		names = append(names, n)
	}
	slices.Sort(names)
	var out []SettingsProblem
	for _, name := range names {
		f, ok := resolver.FindFactory(name)
		switch {
		case !ok:
			out = append(out, SettingsProblem{"MISSING_DIAGNOSTIC_NAME", "Warning with name \"" + name + "\" does not exist"})
		case f.Severity == resolver.FactoryError:
			out = append(out, SettingsProblem{"ERROR_SEVERITY_CHANGED", "Diagnostic \"" + name + "\" is an error. Changing the severity of errors is prohibited"})
		}
	}
	return out
}
