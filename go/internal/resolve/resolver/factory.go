package resolver

// Port of checkers/factory.rs (the factory table is generated: factory_table_gen.go) and of the
// positioning strategies of checkers/positioning.rs the ported phases use
// (SourceElementPositioningStrategies over the ktrs CST).

import (
	"fmt"
	"sort"

	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
	"github.com/agatan/ktrs/go/internal/syntax"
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

// markStrategy is checkers::positioning::mark: the range of a strategy, false when the element
// is invalid (it ends in a syntax error).
func markStrategy(tree *syntax.Tree, node syntax.NodeID, s Strategy, view TreeView) (uint32, uint32, bool) {
	switch s {
	case StrategyCommas:
	default:
		if HasSyntaxErrors(tree, node, view) {
			return 0, 0, false
		}
	}
	switch s {
	case StrategyWholeElement:
		a, b := MarkElement(tree, node)
		return a, b, true
	case StrategyImportLastButOneName:
		target := node
		if r, ok := importedReference(tree, node); ok && tree.Kind(r) == syntax.DOT_QUALIFIED_EXPRESSION {
			if rcv := childNodes(tree, r); len(rcv) > 0 && tree.Kind(rcv[0]) == syntax.DOT_QUALIFIED_EXPRESSION {
				if sel, ok := strategySelector(tree, rcv[0]); ok {
					target = sel
				}
			}
		}
		a, b := MarkElement(tree, target)
		return a, b, true
	}
	if tokens, ok := modifierStrategyTokens[s]; ok {
		a, b := markModifierSet(tree, node, tokens)
		return a, b, true
	}
	panic(fmt.Sprintf("resolver: positioning strategy %v is not ported yet (checkers/positioning.rs)", s))
}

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
