package resolver

// Port of checkers/factory.rs (the factory table is generated: factory_table_gen.go); the
// positioning strategies are in positioning.go.

import (
	"fmt"
	"sort"

	ts "github.com/agatan/kestrel/internal/sema/typesystem"
	"github.com/agatan/kestrel/internal/syntax"
)

// FactorySeverity is the Severity of a factory definition (FIXED_WARNING only exists as an
// effective severity).
type FactorySeverity uint8

const (
	FactoryError FactorySeverity = iota
	FactoryWarning
	FactoryInfo
)

// Factory is a diagnostic factory of FirErrors / FirJvmErrors.
type Factory struct {
	Name        string
	Severity    FactorySeverity
	Positioning Positioning
	// Arity is the number of parameters.
	Arity uint8
	// Deprecation is, for the _WARNING / _ERROR halves of a KtDiagnosticFactoryForDeprecation,
	// the feature that turns the warning into the error.
	Deprecation *DeprecationFeature
}

// DeprecationFeature is KtDiagnosticFactoryForDeprecation.deprecatingFeature.
type DeprecationFeature struct {
	Name  string
	Since *ts.LanguageVersion
}

// DefaultSeverity: INFO diagnostics are not rendered by the CLI.
func (f *Factory) DefaultSeverity() Severity {
	if f.Severity == FactoryError {
		return SeverityError
	}
	return SeverityWarning
}

// ChooseDeprecationFactory is KtDiagnosticFactoryForDeprecation.chooseFactory: NAME_ERROR when
// the deprecating feature is enabled, else NAME_WARNING.
func ChooseDeprecationFactory(base string, language *LanguageVersionSettings) *Factory {
	warning := FactoryNamed(base + "_WARNING")
	feature := warning.Deprecation
	if feature == nil {
		panic(fmt.Sprintf("resolver: %s is not a deprecation factory", base))
	}
	enabled, ok := language.ExplicitFeatures[feature.Name]
	if !ok {
		enabled = feature.Since != nil && feature.Since.AtMost(language.LanguageVersion)
	}
	if enabled {
		return FactoryNamed(base + "_ERROR")
	}
	return warning
}

// FactoryNamed is the factory named name; it panics for unknown names (checkers only use names
// of the generated table, so an unknown name is a programming error).
func FactoryNamed(name string) *Factory {
	f, ok := FindFactory(name)
	if !ok {
		panic("resolver: unknown diagnostic factory " + name)
	}
	return f
}

// FindFactory is the factory named name, if it exists.
func FindFactory(name string) (*Factory, bool) {
	i := sort.Search(len(factories), func(i int) bool { return factories[i].Name >= name })
	if i < len(factories) && factories[i].Name == name {
		return &factories[i], true
	}
	return nil, false
}

// AllFactories are all factories, sorted by name.
func AllFactories() []Factory { return factories }

// strategySelector is P.selector: the child after the dot of a qualified expression.
func strategySelector(tree *syntax.Tree, n syntax.NodeID) (syntax.NodeID, bool) {
	switch tree.Kind(n) {
	case syntax.DOT_QUALIFIED_EXPRESSION, syntax.SAFE_ACCESS_EXPRESSION, syntax.ERROR_SAFE_ACCESS_EXPRESSION:
		seenOp := false
		for _, c := range childNodes(tree, n) {
			switch k := tree.Kind(c); {
			case k == syntax.DOT || k == syntax.SAFE_ACCESS || k == syntax.ERROR_SAFE_ACCESS:
				seenOp = true
			case seenOp:
				return c, true
			}
		}
	}
	return 0, false
}
