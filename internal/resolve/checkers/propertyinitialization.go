package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/property_initialization.rs:
// FirMemberPropertiesChecker and FirTopLevelPropertiesChecker (checkPropertyInitializer,
// checkProperty, reportMustBeInitialized of FirPropertyInitializationChecks.kt) of kotlinc
// 2.4.21, reading the initialization facts the control-flow analyses recorded (body/cfa).

import (
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/dfa"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// memberPropertiesChecker is FirMemberPropertiesChecker.
func memberPropertiesChecker(ctx *Context, d *DeclNode, r *Reporter) {
	class, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	facts, hasFacts := ctx.Bodies.PropertyInitialization(body.InitializationOwner{Class: dfa.DeclKey{Body: d.Arena.Body, Decl: d.Id}})
	reachedDeadEnd := hasFacts && facts.DeadEnd == body.DeadEndEnter
	for _, m := range class.Declarations {
		if _, ok := d.Arena.Decl(m).Kind.(*hir.PropertyDecl); ok {
			checkProperty(ctx, d, d.Arena, m, facts, hasFacts, !reachedDeadEnd, r)
		}
		if hasFacts && facts.DeadEnd == body.DeadEndAfter && facts.After == m {
			reachedDeadEnd = true
		}
	}
}

// topLevelPropertiesChecker is FirTopLevelPropertiesChecker.
func topLevelPropertiesChecker(ctx *Context, r *Reporter) {
	facts, hasFacts := ctx.Bodies.PropertyInitialization(body.InitializationOwner{IsFile: true})
	a := Arena{A: &ctx.File.Arena}
	for _, d := range ctx.File.Declarations {
		if _, ok := ctx.File.Arena.Decl(d).Kind.(*hir.PropertyDecl); ok {
			checkProperty(ctx, nil, a, d, facts, hasFacts, true, r)
		}
	}
}

type checkedProperty struct {
	arena  Arena
	decl   *hir.Decl
	p      *hir.PropertyDecl
	symbol sema.CallableSymbol
	status sema.Status
}

func (p *checkedProperty) accessor(id sema.DeclId) *hir.AccessorDecl {
	if id == 0 {
		return nil
	}
	a, _ := p.arena.Decl(id).Kind.(*hir.AccessorDecl)
	return a
}

func (p *checkedProperty) hasImplementation(id sema.DeclId) bool {
	a := p.accessor(id)
	return a != nil && !a.IsDefault && a.Body != nil
}

func (p *checkedProperty) hasSetterImplementation() bool { return p.hasImplementation(p.p.Setter) }

func (p *checkedProperty) hasAnyAccessorImplementation() bool {
	return p.hasImplementation(p.p.Getter) || p.hasSetterImplementation()
}

func (p *checkedProperty) hasAllAccessorImplementation() bool {
	return p.hasImplementation(p.p.Getter) && (!p.p.IsVar || p.hasSetterImplementation())
}

// explicitBackingField is the explicit backing field and whether it has an initializer (nil:
// none).
func (p *checkedProperty) explicitBackingField() (*hir.Decl, bool) {
	if p.p.BackingField == 0 {
		return nil, false
	}
	field := p.arena.Decl(p.p.BackingField)
	if bf, ok := field.Kind.(*hir.BackingFieldDecl); ok && !bf.IsDefault {
		return field, bf.Initializer != nil
	}
	return nil, false
}

func (p *checkedProperty) isAbstract() bool {
	return p.status.Modality == sema.Abstract || p.decl.Modifiers.Has(hir.ModAbstract)
}
func (p *checkedProperty) isLateinit() bool { return p.decl.Modifiers.Has(hir.ModLateinit) }
func (p *checkedProperty) isStatic() bool   { return p.decl.Modifiers.Has(hir.ModStatic) }

func codeSource(ctx *Context, a Arena, code hir.Code) (sema.Source, bool) {
	root, ok := codeRoot(ctx, a, code)
	if !ok {
		return sema.Source{}, false
	}
	return root.Expr.Source, true
}

func noExplicitType(p *checkedProperty) bool {
	if !isImplicitTypeRef(p.arena.TypeRef(p.p.ReturnType)) {
		return false
	}
	t, ok := p.symbol.Data().ReturnType.Get()
	if !ok || t.Kind() != sema.KError {
		return false
	}
	e := t.Data().Error()
	return e.Tag == sema.ErrOther && (strings.HasPrefix(e.Text, "Cannot infer variable type without initializer") || e.Text == "getter without expression body")
}

// propertyHasBackingField is FirProperty.hasBackingField of a declaration of arena.
func propertyHasBackingField(ctx *Context, a Arena, p *hir.PropertyDecl, symbol sema.CallableSymbol, status sema.Status) bool {
	accessors, _ := symbol.Data().Accessors.Get()
	field := accessors.BackingField
	return body.HasBackingField(p, status, a.Decl, func(code hir.Code) bool {
		if field == 0 {
			return false
		}
		if !a.IsFile() {
			return body.ArenaRefersTo(a.A, field)
		}
		b, _, ok := ctx.Bodies.Resolved(code.Body)
		return ok && body.ArenaRefersTo(b, field)
	})
}

func checkProperty(ctx *Context, containing *DeclNode, a Arena, id sema.DeclId, facts body.PropertyInitialization, hasFacts, reachable bool, r *Reporter) {
	decl := a.Decl(id)
	p, ok := decl.Kind.(*hir.PropertyDecl)
	if !ok || !decl.Source.IsReal() || p.IsDestructuringContainer || p.DestructuringContainer != 0 {
		return
	}
	s := ctx.SymbolOf(a, id)
	if s.Kind != resolver.DeclCallable {
		return
	}
	property := &checkedProperty{a, decl, p, s.Callable, resolver.CallableStatus(ctx.R, s.Callable)}
	assigned, hasAssigned := false, hasFacts
	if hasFacts {
		for _, x := range facts.DefinitelyAssigned {
			if x == id {
				assigned = true
				break
			}
		}
	}
	checkPropertyInitializer(ctx, containing, property, assigned, hasAssigned, reachable, r)
	if containing == nil {
		return
	}
	cd, ok := containing.Decl.Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	isInterface := cd.ClassKind == sema.KindInterface
	isAbstract := property.isAbstract()
	visibility := resolver.CallableVisibility(ctx.R, s.Callable)
	getter := property.accessor(p.Getter)
	getterIsDefault := getter == nil || getter.IsDefault
	if isInterface && (visibility == sema.Private || visibility == sema.PrivateToThis) && !isAbstract && getterIsDefault && !decl.Modifiers.Has(hir.ModInCompanionBlock) {
		r.Report(decl.Source, "PRIVATE_PROPERTY_IN_INTERFACE")
	}
	if isAbstract {
		if class, ok := containing.Class(); ok && !cd.IsAnonymousObject {
			modality := ctx.R.Modality(class)
			canHaveAbstract := isInterface || modality == sema.Abstract || modality == sema.Sealed || cd.ClassKind == sema.KindEnumClass
			if !canHaveAbstract {
				r.Report(decl.Source, "ABSTRACT_PROPERTY_IN_NON_ABSTRACT_CLASS", resolver.DeclarationName(resolver.CallableSym(s.Callable)), resolver.DeclarationName(resolver.ClassSym(class)))
				return
			}
		}
		if p.Initializer != nil {
			if src, ok := codeSource(ctx, a, *p.Initializer); ok {
				r.Report(src, "ABSTRACT_PROPERTY_WITH_INITIALIZER")
			}
		}
		if p.Delegate != nil {
			if src, ok := codeSource(ctx, a, *p.Delegate); ok {
				r.Report(src, "ABSTRACT_DELEGATED_PROPERTY")
			}
		}
	}
	insideExpect := isInsideClassWith(ctx, containing, sema.StatusExpect)
	if decl.Modifiers.Has(hir.ModOpen) && isInterface && !decl.Modifiers.Has(hir.ModAbstract) && property.status.Modality == sema.Abstract && !insideExpect {
		r.Report(decl.Source, "REDUNDANT_OPEN_IN_INTERFACE")
	}
}

// isInsideClassWith: the containing class or an enclosing regular class has the status flag.
func isInsideClassWith(ctx *Context, containing *DeclNode, flag uint32) bool {
	if containing != nil {
		if c, ok := containing.Class(); ok && ctx.R.ClassStatus(c).Has(flag) {
			return true
		}
	}
	for i := len(ctx.ContainingDeclarations) - 1; i >= 0; i-- {
		c := ctx.ContainingDeclarations[i]
		if k, ok := c.Decl.Kind.(*hir.ClassDecl); ok && !k.IsAnonymousObject && c.Symbol.Kind == resolver.DeclClass && ctx.R.ClassStatus(c.Symbol.Class).Has(flag) {
			return true
		}
	}
	return false
}

func effectiveModality(ctx *Context, p *checkedProperty, containing *DeclNode) sema.Modality {
	if p.status.Modality == sema.Open && containing != nil {
		if c, ok := containing.Class(); ok && ctx.R.Modality(c) == sema.Final {
			return sema.Final
		}
	}
	return p.status.Modality
}

func checkPropertyInitializer(ctx *Context, containing *DeclNode, property *checkedProperty, assigned, hasAssigned, reachable bool, r *Reporter) {
	decl, p := property.decl, property.p
	isInterface := false
	if containing != nil {
		if k, ok := containing.Decl.Kind.(*hir.ClassDecl); ok && !k.IsAnonymousObject && k.ClassKind == sema.KindInterface {
			isInterface = true
		}
	}
	inInterfaceAndNonStatic := isInterface && !property.isStatic()
	if property.isAbstract() {
		if p.Initializer == nil && p.Delegate == nil && noExplicitType(property) {
			r.Report(decl.Source, "ABSTRACT_PROPERTY_WITHOUT_TYPE")
		}
		return
	}
	backingFieldRequired := propertyHasBackingField(ctx, property.arena, p, property.symbol, property.status)
	if inInterfaceAndNonStatic && backingFieldRequired && property.hasAnyAccessorImplementation() {
		r.Report(decl.Source, "BACKING_FIELD_IN_INTERFACE")
	}
	isExpect := property.status.Has(sema.StatusExpect) || (containing != nil && isInsideClassWith(ctx, containing, sema.StatusExpect))
	field, fieldHasInitializer := property.explicitBackingField()
	if p.Initializer != nil {
		src, ok := codeSource(ctx, property.arena, *p.Initializer)
		if !ok {
			return
		}
		switch {
		case inInterfaceAndNonStatic:
			r.Report(src, "PROPERTY_INITIALIZER_IN_INTERFACE")
		case isExpect:
			r.Report(src, "EXPECTED_PROPERTY_INITIALIZER")
		case !backingFieldRequired:
			r.Report(src, "PROPERTY_INITIALIZER_NO_BACKING_FIELD")
		case p.Receiver != nil && !isCompanionExtension(property.decl):
			r.Report(src, "EXTENSION_PROPERTY_WITH_BACKING_FIELD")
		}
		return
	}
	if p.Delegate != nil {
		src, ok := codeSource(ctx, property.arena, *p.Delegate)
		if !ok {
			return
		}
		switch {
		case inInterfaceAndNonStatic:
			r.Report(src, "DELEGATED_PROPERTY_IN_INTERFACE")
		case isExpect:
			r.Report(src, "EXPECTED_DELEGATED_PROPERTY")
		}
		return
	}
	accessorIsExternal := func(id sema.DeclId) bool {
		return id != 0 && property.arena.Decl(id).Modifiers.Has(hir.ModExternal)
	}
	isExternal := property.status.Has(sema.StatusExternal) ||
		(accessorIsExternal(p.Getter) && (!p.IsVar || accessorIsExternal(p.Setter))) ||
		(containing != nil && isInsideClassWith(ctx, containing, sema.StatusExternal))
	getter := property.accessor(p.Getter)
	noType := noExplicitType(property) && field == nil && getter != nil && (getter.IsDefault || getter.Body != nil)
	modality := effectiveModality(ctx, property, containing)
	visibility := resolver.CallableVisibility(ctx.R, property.symbol)
	isPrivateInClass := containing != nil && (visibility == sema.Private || visibility == sema.PrivateToThis)
	isCorrectlyInitialized := (field != nil && fieldHasInitializer) || (assigned && !property.hasSetterImplementation() && (modality != sema.Open || isPrivateInClass))
	initializationError := false
	fieldIsLateinit := field != nil && field.Modifiers.Has(hir.ModLateinit)
	if backingFieldRequired && !inInterfaceAndNonStatic && !property.isLateinit() && !fieldIsLateinit && !isExpect && !isExternal {
		if p.Receiver != nil && !property.hasAllAccessorImplementation() && field == nil {
			r.Report(decl.Source, "EXTENSION_PROPERTY_MUST_HAVE_ACCESSORS_OR_BE_ABSTRACT")
			initializationError = true
		} else if !isCorrectlyInitialized && reachable {
			initializationError = true
			if hasAssigned {
				deprecationWarning := !supports(ctx, FeatureProhibitOpenValDeferredInitialization) && modality == sema.Open && !p.IsVar && assigned
				source := decl.Source
				if field != nil {
					source = field.Source
				}
				reportMustBeInitialized(ctx, containing, property, assigned, modality, source, deprecationWarning, r)
			}
		}
	}
	if !initializationError && noType {
		if property.isLateinit() {
			r.Report(decl.Source, "LATEINIT_PROPERTY_WITHOUT_TYPE")
		} else {
			r.Report(decl.Source, "PROPERTY_WITH_NO_TYPE_NO_INITIALIZER")
		}
	}
	if property.isLateinit() {
		if isExpect {
			r.Report(decl.Source, "EXPECTED_LATEINIT_PROPERTY")
		}
		if supports(ctx, FeatureEnableDfaWarningsInK2) && backingFieldRequired && field == nil && !inInterfaceAndNonStatic && isCorrectlyInitialized && !hasTransientAnnotation(property) {
			r.Report(decl.Source, "UNNECESSARY_LATEINIT")
		}
	}
}

var transientAnnotations = []string{"kotlin/jvm/Transient", "kotlinx/serialization/Transient"}

func hasTransientAnnotation(p *checkedProperty) bool {
	has := func(s sema.CallableSymbol) bool {
		as, _ := s.Data().Annotations.Get()
		for _, a := range as {
			for _, t := range transientAnnotations {
				if a.ClassId == sema.ParseClassId(t) {
					return true
				}
			}
		}
		return false
	}
	if has(p.symbol) {
		return true
	}
	accessors, _ := p.symbol.Data().Accessors.Get()
	return accessors.BackingField != 0 && has(accessors.BackingField)
}

// isCompanionExtension: a companion extension (`companion fun T.f()`).
func isCompanionExtension(d *hir.Decl) bool {
	hasReceiver := false
	switch k := d.Kind.(type) {
	case *hir.FunctionDecl:
		hasReceiver = k.Receiver != nil
	case *hir.PropertyDecl:
		hasReceiver = k.Receiver != nil
	}
	return hasReceiver && d.Modifiers.Has(hir.ModCompanion)
}

func reportMustBeInitialized(ctx *Context, containing *DeclNode, p *checkedProperty, assigned bool, modality sema.Modality, source sema.Source, openValWarning bool, r *Reporter) {
	field, _ := p.explicitBackingField()
	suggestFinal := containing != nil && !p.hasSetterImplementation() && modality != sema.Final && assigned
	suggestAbstract := containing != nil && !p.isStatic() && !p.hasAnyAccessorImplementation() && field == nil
	hasPrimaryConstructor := false
	if containing != nil {
		if k, ok := containing.Decl.Kind.(*hir.ClassDecl); ok {
			for _, m := range k.Declarations {
				if c, ok := containing.Arena.Decl(m).Kind.(*hir.ConstructorDecl); ok && c.IsPrimary {
					hasPrimaryConstructor = true
					break
				}
			}
		}
	}
	missedWarning := !supports(ctx, FeatureProhibitMissedMustBeInitializedWhenThereIsNoPrimaryConstructor) && containing != nil && !hasPrimaryConstructor && assigned
	warning := missedWarning || openValWarning
	var factory string
	switch {
	case field != nil:
		factory = "EXPLICIT_FIELD_MUST_BE_INITIALIZED"
	case suggestFinal && suggestAbstract:
		factory = "MUST_BE_INITIALIZED_OR_FINAL_OR_ABSTRACT"
	case suggestFinal:
		factory = "MUST_BE_INITIALIZED_OR_BE_FINAL"
	case suggestAbstract:
		factory = "MUST_BE_INITIALIZED_OR_BE_ABSTRACT"
	default:
		factory = "MUST_BE_INITIALIZED"
	}
	if warning && field == nil {
		factory += "_WARNING"
	}
	r.Report(source, factory)
}
