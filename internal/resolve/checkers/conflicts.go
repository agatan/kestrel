package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/conflicts (kotlinc 2.4.21
// FirConflictsDeclarationChecker, FirDeclarationCollector, FirRedeclarationPresenter,
// FirConflictsExpressionChecker, FirPackageConflictsWithClassifierChecker, FirJvmConflictsChecker).

import (
	"slices"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type conflictingKind uint8

const (
	conflictCallable conflictingKind = iota
	conflictClass
	// conflictAliasConstructor is a constructor seen through a type alias.
	conflictAliasConstructor
)

// conflicting is a declaration taking part in conflict detection.
type conflicting struct {
	kind     conflictingKind
	callable sema.CallableSymbol
	class    sema.ClassSymbol
}

func (c conflicting) isFunctionLike() bool {
	switch c.kind {
	case conflictCallable:
		k := c.callable.Kind()
		return k == sema.CallableFunction || k == sema.CallableConstructor
	case conflictAliasConstructor:
		return true
	}
	return false
}

func (c conflicting) isConstructor() bool {
	return c.kind != conflictClass && c.callable.Kind() == sema.CallableConstructor
}

func (c conflicting) origin() sema.Origin {
	if c.kind == conflictCallable {
		return c.callable.Data().Origin
	}
	return c.class.Data().Origin
}

// ---- FirRedeclarationPresenter

func presentCallablePrefix(b *strings.Builder, c sema.CallableSymbol) {
	b.WriteByte('<')
	for range c.Data().TypeParameters {
		b.WriteByte(',')
	}
	b.WriteString(">[")
	if sig, ok := c.Data().Signature.Get(); ok && sig != nil && sig.Receiver != 0 {
		b.WriteByte(',')
	}
	b.WriteByte(']')
}

func presentCallableId(b *strings.Builder, c sema.CallableSymbol) {
	id := c.Data().Id
	b.WriteString(id.Package.String())
	b.WriteByte('/')
	if id.Class != 0 {
		b.WriteString(id.Class.Relative().String())
		b.WriteByte('.')
	}
	b.WriteString(id.Name.String())
}

func presentValueParameters(b *strings.Builder, c sema.CallableSymbol) {
	b.WriteByte('(')
	if sig, ok := c.Data().Signature.Get(); ok && sig != nil {
		for _, p := range sig.ValueParameters {
			if p.VarargElement != 0 {
				b.WriteString("vararg ")
			}
			b.WriteByte(',')
		}
	}
	b.WriteByte(')')
}

func presentFunction(c sema.CallableSymbol) string {
	var b strings.Builder
	presentCallablePrefix(&b, c)
	presentCallableId(&b, c)
	presentValueParameters(&b, c)
	return b.String()
}

func presentVariable(c sema.CallableSymbol) string {
	var b strings.Builder
	presentCallablePrefix(&b, c)
	presentCallableId(&b, c)
	if c.Kind() == sema.CallableField {
		b.WriteString("#f")
	}
	return b.String()
}

func presentClassLike(id sema.ClassId) string {
	return "<>[]" + id.Package().String() + "/" + id.Relative().String()
}

func presentConstructor(c sema.CallableSymbol, owner sema.ClassId) string {
	var b strings.Builder
	b.WriteByte('<')
	for range c.Data().TypeParameters {
		b.WriteByte(',')
	}
	b.WriteString(">[]")
	b.WriteString(owner.Package().String() + "/" + owner.Relative().String())
	presentValueParameters(&b, c)
	return b.String()
}

// flatSig is the flat signature of a declaration (createSignature).
type flatSig struct {
	typeParameters       []sema.TypeParamId
	valueParameterTypes  []sema.TypeId
	hasExtensionReceiver bool
}

func flatSignature(c sema.CallableSymbol, ignoreContextParameters bool) flatSig {
	d := c.Data()
	out := flatSig{typeParameters: d.TypeParameters}
	if sig, ok := d.Signature.Get(); ok && sig != nil {
		if !ignoreContextParameters {
			for _, p := range sig.ContextParameters {
				out.valueParameterTypes = append(out.valueParameterTypes, p.Type)
			}
		}
		if sig.Receiver != 0 {
			out.valueParameterTypes = append(out.valueParameterTypes, sig.Receiver)
			out.hasExtensionReceiver = true
		}
		if c.Kind() == sema.CallableFunction || c.Kind() == sema.CallableConstructor {
			for _, p := range sig.ValueParameters {
				out.valueParameterTypes = append(out.valueParameterTypes, p.Type)
			}
		}
	}
	return out
}

// flatSignatureForPossiblyShadowedExtension is createSignatureForPossiblyShadowedExtension.
func flatSignatureForPossiblyShadowedExtension(c sema.CallableSymbol) flatSig {
	d := c.Data()
	out := flatSig{typeParameters: d.TypeParameters}
	if sig, ok := d.Signature.Get(); ok && sig != nil && c.Kind() == sema.CallableFunction {
		for _, p := range sig.ValueParameters {
			out.valueParameterTypes = append(out.valueParameterTypes, p.Type)
		}
	}
	return out
}

// withComparisonState is signatureComparisonStateIfEquallyOrMoreSpecific: false when specific
// is not equally or more specific than general; otherwise then runs with isLessSpecific.
func withComparisonState(ctx *Context, specific, general *flatSig, then func(less func(s, g sema.TypeId) bool) bool) (bool, bool) {
	if specific.hasExtensionReceiver != general.hasExtensionReceiver || len(specific.valueParameterTypes) != len(general.valueParameterTypes) {
		return false, false
	}
	phase := ctx.Bodies.Phase()
	if phase == nil {
		if len(general.typeParameters) > 0 {
			return false, false
		}
		less := func(s, g sema.TypeId) bool { return !isSubtypeOf(ctx, s, g) }
		for i, s := range specific.valueParameterTypes {
			if less(s, general.valueParameterTypes[i]) {
				return false, false
			}
		}
		return then(less), true
	}
	session := phase.CallSession(ctx.Session)
	c := session.Ctx
	cs := session.Inference.NewSystem(nil)
	var subst []ts.ParamSubstitution
	for _, p := range general.typeParameters {
		v := inference.NewTypeParameterBasedTypeVariable(p)
		cs.RegisterVariable(v)
		subst = append(subst, ts.ParamSubstitution{Param: p, Type: sema.TypeVariableType(v, false)})
	}
	substitutor := ts.CreateSubstitutorByMap(subst, false)
	position := inference.Position(inference.PosSimpleConstraintSystem)
	for _, ps := range subst {
		for _, bound := range c.GetUpperBounds(ps.Param) {
			cs.AddSubtypeConstraint(ps.Type, substitutor.SubstituteOrSelf(c, bound), position)
		}
	}
	isLessSpecific := func(s, g sema.TypeId) bool {
		depends := len(general.typeParameters) > 0 && c.Contains(g, func(t sema.TypeId) bool {
			return t.Kind() == sema.KTypeParameter && slices.Contains(general.typeParameters, t.Value().Param)
		})
		if !depends {
			return !ts.IsSubtypeOf(c.NewTypeCheckerState(true, false), s, g)
		}
		substituted := substitutor.SubstituteOrSelf(c, g)
		// captureFromArgument of ConeSimpleConstraintSystemImpl.
		specific := ts.PrepareType(c, s)
		if captured, ok := c.CaptureFromExpression(specific); ok {
			specific = captured
		}
		cs.AddSubtypeConstraint(specific, substituted, position)
		return cs.HasContradiction()
	}
	for i, s := range specific.valueParameterTypes {
		if isLessSpecific(s, general.valueParameterTypes[i]) {
			return false, false
		}
	}
	return then(func(s, g sema.TypeId) bool {
		less := false
		cs.RunTransaction(func() bool {
			less = isLessSpecific(s, g)
			return !less
		})
		return less
	}), true
}

func contextParameterTypes(c sema.CallableSymbol) []sema.TypeId {
	sig, ok := c.Data().Signature.Get()
	if !ok || sig == nil {
		return nil
	}
	out := make([]sema.TypeId, len(sig.ContextParameters))
	for i, p := range sig.ContextParameters {
		out[i] = p.Type
	}
	return out
}

// isShadowingContextParameters is isShadowingContextParameters(a, b).
func isShadowingContextParameters(a, b sema.CallableSymbol, less func(s, g sema.TypeId) bool) bool {
	ca, cb := contextParameterTypes(a), contextParameterTypes(b)
	for _, ta := range ca {
		found := false
		for _, tb := range cb {
			if !less(tb, ta) {
				found = true
				break
			}
		}
		if !found {
			return false
		}
	}
	return true
}

const maxComplexityForContextParameters = 16

type conflictState uint8

const (
	stateConflict conflictState = iota
	stateContextParameterShadowing
	stateNoConflict
)

// contextParameterConflictState is getConflictStateWithContextParameters.
func contextParameterConflictState(ctx *Context, a, b sema.CallableSymbol) conflictState {
	sa, sb := flatSignature(a, true), flatSignature(b, true)
	none := func(func(s, g sema.TypeId) bool) bool { return true }
	_, ok1 := withComparisonState(ctx, &sa, &sb, none)
	_, ok2 := withComparisonState(ctx, &sb, &sa, none)
	if !ok1 || !ok2 {
		return stateNoConflict
	}
	if len(contextParameterTypes(a))*len(contextParameterTypes(b)) > maxComplexityForContextParameters {
		return stateNoConflict
	}
	bShadowsA, ok := withComparisonState(ctx, &sa, &sb, func(less func(s, g sema.TypeId) bool) bool { return isShadowingContextParameters(b, a, less) })
	if !ok || !bShadowsA {
		return stateNoConflict
	}
	if aShadowsB, ok := withComparisonState(ctx, &sb, &sa, func(less func(s, g sema.TypeId) bool) bool { return isShadowingContextParameters(a, b, less) }); ok && aShadowsB {
		return stateConflict
	}
	return stateContextParameterShadowing
}

// isExtensionShadowedByMemberSignature is isExtensionShadowedByMember after the value
// parameter checks.
func isExtensionShadowedByMemberSignature(ctx *Context, extension, member sema.CallableSymbol) bool {
	if len(contextParameterTypes(extension))*len(contextParameterTypes(member)) > maxComplexityForContextParameters {
		return false
	}
	se, sm := flatSignatureForPossiblyShadowedExtension(extension), flatSignature(member, true)
	r, ok := withComparisonState(ctx, &se, &sm, func(less func(s, g sema.TypeId) bool) bool {
		return isShadowingContextParameters(member, extension, less)
	})
	return ok && r
}

var lowPriorityClassId = sema.ParseClassId("kotlin/internal/LowPriorityInOverloadResolution")

func conflictingAnnotations(x conflicting) []sema.AnnotationValue {
	if x.kind == conflictClass {
		return classAnnotations(x.class)
	}
	return callableAnnotations(x.callable)
}

func conflictingHasAnnotation(x conflicting, id sema.ClassId) bool {
	return slices.ContainsFunc(conflictingAnnotations(x), func(a sema.AnnotationValue) bool { return a.ClassId == id })
}

// conflictStateOf is getConflictState.
func conflictStateOf(ctx *Context, a, b conflicting) conflictState {
	if conflictingHasAnnotation(a, lowPriorityClassId) != conflictingHasAnnotation(b, lowPriorityClassId) {
		return stateNoConflict
	}
	if a.kind == conflictClass || b.kind == conflictClass {
		return stateConflict
	}
	ca, cb := a.callable, b.callable
	if areCompatibleMainFunctions(ctx, ca, cb) {
		return stateNoConflict
	}
	isFinal := func(c sema.CallableSymbol) bool {
		s, ok := c.Data().Status.Get()
		return ok && s.Modality == sema.Final
	}
	if isFinal(ca) && isFinal(cb) && (isDeprecationHiddenSymbol(ca) || isDeprecationHiddenSymbol(cb)) {
		return stateNoConflict
	}
	isStatic := func(c sema.CallableSymbol) bool {
		s, ok := c.Data().Status.Get()
		return ok && s.Has(sema.StatusStatic)
	}
	if ca.Kind() != sema.CallableEnumEntry && cb.Kind() != sema.CallableEnumEntry && isStatic(ca) != isStatic(cb) {
		return stateNoConflict
	}
	return contextParameterConflictState(ctx, ca, cb)
}

func areCompatibleMainFunctions(ctx *Context, a, b sema.CallableSymbol) bool {
	file := func(c sema.CallableSymbol) (sema.FileId, bool) {
		o := c.Data().Origin
		return o.File, o.Kind == sema.OriginSource
	}
	fa, oka := file(a)
	fb, okb := file(b)
	return (fa != fb || oka != okb) && representsMainFunction(ctx, a) && representsMainFunction(ctx, b)
}

// representsMainFunction is representsMainFunctionAllowingConflictingOverloads.
func representsMainFunction(ctx *Context, c sema.CallableSymbol) bool {
	d := c.Data()
	if c.Kind() != sema.CallableFunction || c.Name().String() != "main" || d.Id.Class != 0 {
		return false
	}
	status, ok := d.Status.Get()
	if !ok || (status.Visibility != sema.Public && status.Modality != sema.Final) {
		return false
	}
	if status.Flags&^(sema.StatusSuspend|sema.StatusHasStableParameterNames|sema.StatusReturnValueMustUse|sema.StatusReturnValueIgnorable) != 0 {
		return false
	}
	sig, ok := d.Signature.Get()
	if !ok || sig == nil || sig.Receiver != 0 || len(d.TypeParameters) > 0 || len(sig.ContextParameters) > 0 {
		return false
	}
	rt, ok := d.ReturnType.Get()
	if !ok || !ts.IsUnit(fullyExpanded(ctx, rt)) {
		return false
	}
	switch len(sig.ValueParameters) {
	case 0:
		return true
	case 1:
		t := fullyExpanded(ctx, sig.ValueParameters[0].Type)
		if t.ClassId() != arrayClassId {
			return false
		}
		args := t.TypeArguments()
		if len(args) != 1 || (args[0].Kind != sema.ProjInvariant && args[0].Kind != sema.ProjOut) {
			return false
		}
		e := args[0].Type
		return fullyExpanded(ctx, e).ClassId() == sema.StandardClassIDs().String && !e.IsMarkedNullable()
	}
	return false
}

type conflictEntry struct {
	d       conflicting
	symbols []conflicting
}

// declarationCollector is FirDeclarationCollector.collect.
type declarationCollector struct {
	byRepresentation map[string][]conflicting
	conflicts        []conflictEntry
	shadowed         []conflictEntry
	topLevel         bool
}

func newDeclarationCollector(topLevel bool) *declarationCollector {
	return &declarationCollector{byRepresentation: map[string][]conflicting{}, topLevel: topLevel}
}

func entryOf(list *[]conflictEntry, d conflicting) *conflictEntry {
	for i := range *list {
		if (*list)[i].d == d {
			return &(*list)[i]
		}
	}
	*list = append(*list, conflictEntry{d: d})
	return &(*list)[len(*list)-1]
}

func (c *declarationCollector) collect(ctx *Context, d conflicting, representation string) {
	group := c.byRepresentation[representation]
	if slices.Contains(group, d) {
		return
	}
	group = append(group, d)
	c.byRepresentation[representation] = group
	var others []conflicting
	for _, o := range group {
		if o != d {
			others = append(others, o)
		}
	}
	entryOf(&c.conflicts, d)
	var shadowing []conflicting
	for _, o := range others {
		switch conflictStateOf(ctx, d, o) {
		case stateConflict:
			e := entryOf(&c.conflicts, d)
			e.symbols = append(e.symbols, o)
			oe := entryOf(&c.conflicts, o)
			if !slices.Contains(oe.symbols, d) {
				oe.symbols = append(oe.symbols, d)
			}
		case stateContextParameterShadowing:
			shadowing = append(shadowing, o)
		}
		if c.topLevel && conflictStateOf(ctx, o, d) == stateContextParameterShadowing {
			e := entryOf(&c.shadowed, o)
			e.symbols = append(e.symbols, d)
		}
	}
	e := entryOf(&c.shadowed, d)
	e.symbols = append(e.symbols, shadowing...)
}

// isCollectableDecl is isCollectable for a declaration of the checked class or file.
func isCollectableDecl(a Arena, id sema.DeclId) bool {
	d := a.Decl(id)
	switch k := d.Kind.(type) {
	case *hir.FunctionDecl:
		if d.Name == sema.KnownNoNameProvided {
			return false
		}
		return d.Source.IsReal() || d.Source.IsDesugared(sema.DDataClassComponentFunction) || d.Source.IsDesugared(sema.DDataClassCopyFunction)
	case *hir.ClassDecl:
		return !k.IsAnonymousObject && !d.Name.IsSpecial()
	case *hir.TypeAliasDecl:
		return !d.Name.IsSpecial()
	case *hir.PropertyDecl:
		return !d.Source.IsDesugared(sema.DEnumEntriesProperty) && d.Origin != hir.OriginDestructuringDeclarationContainer
	case *hir.EnumEntryDecl:
		return true
	}
	return false
}

// hasErrorTypes: the callable's signature has error types.
func hasErrorTypes(c sema.CallableSymbol) bool {
	sig, ok := c.Data().Signature.Get()
	if !ok || sig == nil {
		return c.Kind() != sema.CallableEnumEntry
	}
	for _, p := range sig.ContextParameters {
		if ts.HasError(p.Type) {
			return true
		}
	}
	for _, p := range sig.ValueParameters {
		if ts.HasError(p.Type) {
			return true
		}
	}
	return sig.Receiver != 0 && ts.HasError(sig.Receiver)
}

func collectConflictDeclaration(ctx *Context, c *declarationCollector, a Arena, id sema.DeclId) {
	if !isCollectableDecl(a, id) {
		return
	}
	s := ctx.SymbolOf(a, id)
	switch s.Kind {
	case resolver.DeclCallable:
		f := s.Callable
		switch f.Kind() {
		case sema.CallableFunction:
			if !hasErrorTypes(f) {
				c.collect(ctx, conflicting{kind: conflictCallable, callable: f}, presentFunction(f))
			}
		case sema.CallableProperty, sema.CallableEnumEntry, sema.CallableField:
			if !hasErrorTypes(f) {
				c.collect(ctx, conflicting{kind: conflictCallable, callable: f}, presentVariable(f))
			}
		}
	case resolver.DeclClass:
		c.collect(ctx, conflicting{kind: conflictClass, class: s.Class}, presentClassLike(s.Class.ClassId()))
		collectConstructors(ctx, c, s.Class)
	}
}

// collectInherited is collectClassMembers for the members named like declared.
func collectInherited(ctx *Context, c *declarationCollector, class sema.ClassSymbol, scope memberscope.TypeScope, declared sema.CallableSymbol) {
	var isFunction bool
	switch declared.Kind() {
	case sema.CallableFunction:
		isFunction = true
	case sema.CallableProperty, sema.CallableEnumEntry:
	default:
		return
	}
	var others []sema.CallableSymbol
	if isFunction {
		scope.ProcessFunctionsByName(declared.Name(), func(o sema.CallableSymbol) { others = append(others, o) })
	} else {
		scope.ProcessPropertiesByName(declared.Name(), func(o sema.CallableSymbol) { others = append(others, o) })
	}
	for _, o := range others {
		if o == declared || hasErrorTypes(o) || !isCollectableInherited(ctx, o) || !isVisibleInClass(ctx, class, o) {
			continue
		}
		rep := presentVariable(o)
		if isFunction {
			rep = presentFunction(o)
		}
		c.collect(ctx, conflicting{kind: conflictCallable, callable: o}, rep)
	}
}

func isCollectableInherited(ctx *Context, o sema.CallableSymbol) bool {
	original := memberscope.UnwrapFakeOverrides(o)
	if memberscope.IsHiddenToOvercomeSignatureClash(original) {
		return false
	}
	switch o.Kind() {
	case sema.CallableFunction, sema.CallableProperty, sema.CallableEnumEntry:
	default:
		return false
	}
	og := original.Data().Origin
	if og.Kind != sema.OriginSource {
		return true
	}
	src := ctx.R.HirFile(og.File).Arena.Decl(og.Decl).Source
	if o.Kind() == sema.CallableFunction {
		return src.Kind == sema.SrcReal || src.IsDesugared(sema.DDataClassComponentFunction) || src.IsDesugared(sema.DDataClassCopyFunction)
	}
	return !src.IsDesugared(sema.DEnumEntriesProperty)
}

func collectConstructors(ctx *Context, c *declarationCollector, k sema.ClassSymbol) {
	for _, x := range constructorsOf(ctx, k) {
		c.collect(ctx, x.d, x.rep)
	}
}

type conflictingWithRep struct {
	d   conflicting
	rep string
}

// constructorsOf is expandedClassWithConstructorsScope().processDeclaredConstructors.
func constructorsOf(ctx *Context, k sema.ClassSymbol) []conflictingWithRep {
	isAlias := k.Data().Like.Tag == sema.LikeTypeAlias
	class := k
	if isAlias {
		class = 0
		if t, ok := ctx.R.AliasExpansion(k); ok && t.ClassId() != 0 {
			class, _ = ctx.classLike(t.ClassId())
		}
	}
	// fullyExpandedClass: a regular class (an alias to a type parameter expands to none).
	if class == 0 || class.Data().Like.Tag != sema.LikeClass {
		return nil
	}
	if kind, ok := ctx.R.ClassKind(class); ok && (kind == sema.KindObject || kind == sema.KindEnumEntry) {
		return nil
	}
	var constructors []sema.CallableSymbol
	if members, ok := class.Data().Members.Get(); ok && members != nil {
		constructors = members.Constructors
	} else if o := class.Data().Origin.Kind; (o == sema.OriginJava || o == sema.OriginJavaSource) && ctx.Bodies.Phase() != nil {
		// The constructors of a Java class come from its (Java) member scope.
		ctx.Bodies.Phase().ScopeSession(ctx.Session).UnsubstitutedScope(class).ProcessDeclaredConstructors(func(c sema.CallableSymbol) {
			constructors = append(constructors, c)
		})
	}
	var out []conflictingWithRep
	for _, ctor := range constructors {
		if hasErrorTypes(ctor) {
			continue
		}
		d := conflicting{kind: conflictCallable, callable: ctor}
		if isAlias {
			d = conflicting{kind: conflictAliasConstructor, class: k, callable: ctor}
		}
		out = append(out, conflictingWithRep{d, presentConstructor(ctor, k.ClassId())})
	}
	return out
}

// conflictSourceOf is the source of a declaration of this file.
func conflictSourceOf(ctx *Context, a Arena, d conflicting) (hir.Source, bool) {
	o := d.origin()
	switch {
	case o.Kind == sema.OriginSource && o.File == ctx.File.Id:
		return ctx.File.Arena.Decl(o.Decl).Source, true
	case o.Kind == sema.OriginLocal && o.File == ctx.File.Id && a.Body != 0 && a.Body == o.Body:
		return a.Decl(o.Decl).Source, true
	}
	return hir.Source{}, false
}

func isPrimaryConstructorOfFile(ctx *Context, f sema.CallableSymbol) bool {
	if f.Kind() != sema.CallableConstructor {
		return false
	}
	o := f.Data().Origin
	if o.Kind != sema.OriginSource || o.File != ctx.File.Id {
		return false
	}
	k, ok := ctx.File.Arena.Decl(o.Decl).Kind.(*hir.ConstructorDecl)
	return ok && k.IsPrimary
}

func isExpectConflicting(ctx *Context, s conflicting) bool {
	if s.kind == conflictClass {
		return ctx.R.ClassStatus(s.class).Has(sema.StatusExpect)
	}
	st, ok := s.callable.Data().Status.Get()
	return ok && st.Has(sema.StatusExpect)
}

func conflictingDeclarationName(s conflicting) string {
	if s.kind == conflictClass {
		return s.class.ClassId().ShortName().String()
	}
	return s.callable.Name().String()
}

func renderConflicting(ctx *Context, s conflicting) string {
	if s.kind == conflictClass {
		return resolver.RenderClassSymbol(ctx.R, ctx.Session, s.class)
	}
	return resolver.RenderCallableSymbol(ctx.R, ctx.Session, s.callable)
}

func renderConflictingList(ctx *Context, symbols []conflicting) string {
	var b strings.Builder
	for _, s := range symbols {
		b.WriteByte('\n')
		b.WriteString(renderConflicting(ctx, s))
	}
	return b.String()
}

// reportConflicts is reportConflicts.
func reportConflicts(ctx *Context, a Arena, c *declarationCollector, containerIsFile bool, container *hir.Source, r *Reporter) {
	for _, e := range c.conflicts {
		d, symbols := e.d, e.symbols
		if len(symbols) == 0 {
			continue
		}
		var source hir.Source
		ok := false
		switch {
		case d.kind == conflictClass:
			if o := d.class.Data().Origin; o.Kind == sema.OriginSource && o.File == ctx.File.Id {
				source, ok = ctx.File.Arena.Decl(o.Decl).Source, true
			}
		case d.kind == conflictCallable && memberscope.UnwrapFakeOverrides(d.callable) != d.callable:
			if container != nil {
				source, ok = *container, true
			}
		default:
			source, ok = conflictSourceOf(ctx, a, d)
		}
		if !ok {
			continue
		}
		if source.IsDesugared(sema.DDataClassComponentFunction) || source.IsDesugared(sema.DDataClassCopyFunction) {
			if container == nil {
				continue
			}
			source = *container
		}
		isPrimary := func(x conflicting) bool {
			switch x.kind {
			case conflictCallable:
				return isPrimaryConstructorOfFile(ctx, x.callable)
			case conflictAliasConstructor:
				return true
			}
			return false
		}
		if isPrimary(d) && !slices.ContainsFunc(symbols, func(s conflicting) bool { return !isPrimary(s) }) {
			continue
		}
		if len(symbols) == 1 && isExpectConflicting(ctx, d) != isExpectConflicting(ctx, symbols[0]) {
			r.Report(source, "EXPECT_AND_ACTUAL_IN_THE_SAME_MODULE", conflictingDeclarationName(d))
			continue
		}
		factory := "REDECLARATION"
		switch {
		case d.isFunctionLike():
			factory = "CONFLICTING_OVERLOADS"
		case d.kind == conflictClass && containerIsFile && slices.ContainsFunc(symbols, func(s conflicting) bool { return s.kind == conflictClass }):
			factory = "CLASSIFIER_REDECLARATION"
		}
		r.Report(source, factory, renderConflictingList(ctx, symbols))
	}
	for _, e := range c.shadowed {
		if len(e.symbols) == 0 {
			continue
		}
		source, ok := conflictSourceOf(ctx, a, e.d)
		if !ok {
			continue
		}
		r.Report(source, "CONTEXTUAL_OVERLOAD_SHADOWED", renderConflictingList(ctx, e.symbols))
	}
}

// conflictsFileChecker is FirConflictsDeclarationChecker for a file.
func conflictsFileChecker(ctx *Context, r *Reporter) {
	file := ctx.File
	a := Arena{A: &file.Arena}
	c := newDeclarationCollector(true)
	var names []sema.Name
	for _, d := range file.Declarations {
		collectConflictDeclaration(ctx, c, a, d)
		if n := file.Arena.Decl(d).Name; !slices.Contains(names, n) {
			names = append(names, n)
		}
	}
	sources := ctx.R.Session(ctx.Session).Sources
	inFile := func(o sema.Origin) bool { return o.Kind == sema.OriginSource && o.File == file.Id }
	for _, name := range names {
		for _, o := range sources.TopLevelCallables(nil, file.Package, name) {
			og := o.Data().Origin
			if og.Kind != sema.OriginSource || og.File == file.Id || hasErrorTypes(o) || isPrivateCallable(o) {
				continue
			}
			rep := presentVariable(o)
			if o.Kind() == sema.CallableFunction {
				rep = presentFunction(o)
			}
			if _, ok := c.byRepresentation[rep]; ok {
				c.collect(ctx, conflicting{kind: conflictCallable, callable: o}, rep)
			}
		}
		classId := sema.TopLevelClassId(file.Package, name)
		var classifiers []sema.ClassSymbol
		if k, ok := sources.ClassLike(classId); ok {
			classifiers = append(classifiers, k)
		} else if k, ok := ctx.classLike(classId); ok && k.Data().Origin.Kind == sema.OriginJavaSource && k.Data().Origin.Session == ctx.Session {
			// The package member scope also sees the Java sources of the module.
			classifiers = append(classifiers, k)
		}
		for _, k := range sources.ClassifierRedeclarations(classId) {
			if !slices.Contains(classifiers, k) {
				classifiers = append(classifiers, k)
			}
		}
		for _, k := range classifiers {
			if inFile(k.Data().Origin) {
				continue
			}
			rep := presentClassLike(classId)
			if _, ok := c.byRepresentation[rep]; ok {
				c.collect(ctx, conflicting{kind: conflictClass, class: k}, rep)
			}
			for _, x := range constructorsOf(ctx, k) {
				if _, ok := c.byRepresentation[x.rep]; ok {
					c.collect(ctx, x.d, x.rep)
				}
			}
		}
	}
	c.conflicts = slices.DeleteFunc(c.conflicts, func(e conflictEntry) bool { return !inFile(e.d.origin()) })
	c.shadowed = slices.DeleteFunc(c.shadowed, func(e conflictEntry) bool { return !inFile(e.d.origin()) })
	for i := range c.conflicts {
		e := &c.conflicts[i]
		if e.d.isConstructor() {
			e.symbols = slices.DeleteFunc(e.symbols, func(s conflicting) bool { return s.isConstructor() })
		}
		e.symbols = slices.DeleteFunc(e.symbols, func(s conflicting) bool { return s.isConstructor() && isVisibleInItsClassOnly(s.callable) })
	}
	reportConflicts(ctx, a, c, true, nil, r)
}

func isVisibleInItsClassOnly(c sema.CallableSymbol) bool {
	s, ok := c.Data().Status.Get()
	return ok && (s.Visibility == sema.Private || s.Visibility == sema.PrivateToThis || s.Visibility == sema.Protected)
}

func isPrivateCallable(c sema.CallableSymbol) bool {
	s, ok := c.Data().Status.Get()
	return ok && s.Visibility == sema.Private
}

// conflictsClassChecker is FirConflictsDeclarationChecker for a class.
func conflictsClassChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	c := newDeclarationCollector(false)
	class, hasClass := d.Class()
	if len(ctx.ContainingDeclarations) == 0 && hasClass {
		collectConstructors(ctx, c, class)
	}
	var scope memberscope.TypeScope
	if phase := ctx.Bodies.Phase(); hasClass && phase != nil {
		scope = phase.ScopeSession(ctx.Session).UnsubstitutedScope(class)
	}
	for _, m := range k.Declarations {
		collectConflictDeclaration(ctx, c, d.Arena, m)
		if scope != nil {
			if s := ctx.SymbolOf(d.Arena, m); s.Kind == resolver.DeclCallable && isCollectableDecl(d.Arena, m) {
				collectInherited(ctx, c, class, scope, s.Callable)
			}
		}
	}
	source := d.Decl.Source
	reportConflicts(ctx, d.Arena, c, false, &source, r)
}

// conflictsBlockChecker is FirConflictsExpressionChecker.
func conflictsBlockChecker(ctx *Context, e *ExprNode, r *Reporter) {
	k, ok := e.Expr.Kind.(*hir.Block)
	if !ok {
		return
	}
	a := e.Arena
	if !isDestructuredParametersBlock(a, k.Statements) {
		var declared []sema.DeclId
		for _, s := range k.Statements {
			if !s.IsDecl {
				continue
			}
			switch dk := a.Decl(s.Decl).Kind.(type) {
			case *hir.PropertyDecl, *hir.TypeAliasDecl:
				declared = append(declared, s.Decl)
			case *hir.ClassDecl:
				if !dk.IsAnonymousObject {
					declared = append(declared, s.Decl)
				}
			}
		}
		reportLocalRedeclarations(ctx, a, declared, r)
	}
	c := newDeclarationCollector(false)
	for _, s := range k.Statements {
		if !s.IsDecl {
			continue
		}
		sym := ctx.SymbolOf(a, s.Decl)
		switch dk := a.Decl(s.Decl).Kind.(type) {
		case *hir.FunctionDecl:
			if sym.Kind == resolver.DeclCallable && sym.Callable.Kind() == sema.CallableFunction && isCollectableDecl(a, s.Decl) && !hasErrorTypes(sym.Callable) {
				c.collect(ctx, conflicting{kind: conflictCallable, callable: sym.Callable}, presentFunction(sym.Callable))
			}
		case *hir.ClassDecl:
			if !dk.IsAnonymousObject && sym.Kind == resolver.DeclClass {
				collectConstructors(ctx, c, sym.Class)
			}
		}
	}
	c.conflicts = slices.DeleteFunc(c.conflicts, func(e conflictEntry) bool { return !e.d.isFunctionLike() })
	reportConflicts(ctx, a, c, false, nil, r)
}

func isDestructuredParametersBlock(a Arena, statements []hir.Stmt) bool {
	if len(statements) == 0 {
		return false
	}
	last := statements[len(statements)-1]
	return !last.IsDecl && a.Expr(last.Expr).Source.IsDesugared(sema.DLambdaDestructuringBlock)
}

// localRedeclarationsChecker is checkForLocalRedeclarations for type and value parameters.
func localRedeclarationsChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if !d.Decl.Source.IsReal() {
		return
	}
	var groups [][]sema.DeclId
	concat := func(xs ...[]sema.DeclId) []sema.DeclId {
		var out []sema.DeclId
		for _, x := range xs {
			out = append(out, x...)
		}
		return out
	}
	switch k := d.Decl.Kind.(type) {
	case *hir.ClassDecl:
		if !k.IsAnonymousObject {
			groups = append(groups, k.TypeParameters)
		}
	case *hir.FunctionDecl:
		groups = append(groups, k.TypeParameters, concat(k.ContextParameters, k.ValueParameters))
	case *hir.PropertyDecl:
		// getDestructuredParameters: the context parameters, and the parameter of a setter that
		// is not the default one.
		parameters := k.ContextParameters
		if k.Setter != 0 && d.Arena.Decl(k.Setter).Source.IsReal() {
			if acc, ok := d.Arena.Decl(k.Setter).Kind.(*hir.AccessorDecl); ok {
				parameters = concat(k.ContextParameters, acc.ValueParameters)
			}
		}
		groups = append(groups, k.TypeParameters, parameters)
	case *hir.ConstructorDecl:
		groups = append(groups, concat(k.ContextParameters, k.ValueParameters))
	case *hir.AnonymousFunctionDecl:
		parameters := concat(k.ContextParameters, k.ValueParameters)
		if k.Body != nil {
			if b, ok := d.Arena.Expr(k.Body.Root).Kind.(*hir.Block); ok && isDestructuredParametersBlock(d.Arena, b.Statements) {
				for _, s := range b.Statements {
					if s.IsDecl {
						parameters = append(parameters, s.Decl)
					}
				}
			}
		}
		groups = append(groups, k.TypeParameters, parameters)
	case *hir.TypeAliasDecl:
		groups = append(groups, k.TypeParameters)
	}
	for _, g := range groups {
		reportLocalRedeclarations(ctx, d.Arena, g, r)
	}
}

// reportLocalRedeclarations is checkForLocalRedeclarations.
func reportLocalRedeclarations(ctx *Context, a Arena, declarations []sema.DeclId, r *Reporter) {
	if len(declarations) <= 1 {
		return
	}
	type named struct {
		name sema.Name
		ids  []sema.DeclId
	}
	var byName []named
	for _, id := range declarations {
		decl := a.Decl(id)
		if decl.Name.IsSpecial() {
			continue
		}
		found := false
		for i := range byName {
			if byName[i].name == decl.Name {
				byName[i].ids = append(byName[i].ids, id)
				found = true
				break
			}
		}
		if !found {
			byName = append(byName, named{decl.Name, []sema.DeclId{id}})
		}
	}
	for _, g := range byName {
		if len(g.ids) <= 1 {
			continue
		}
		var b strings.Builder
		for _, id := range g.ids {
			b.WriteByte('\n')
			if s := ctx.SymbolOf(a, id); s.Kind != resolver.DeclNone {
				b.WriteString(resolver.RenderSym(ctx.R, ctx.Session, resolver.SymOf(s)))
			} else {
				b.WriteString(a.Decl(id).Name.String())
			}
		}
		rendered := b.String()
		for _, id := range g.ids {
			r.Report(a.Decl(id).Source, "REDECLARATION", rendered)
		}
	}
}

// isDeprecationHiddenSymbol is isDeprecationLevelHidden over the symbol's annotations.
func isDeprecationHiddenSymbol(c sema.CallableSymbol) bool {
	if c.Data().Origin.Kind == sema.OriginLocal {
		return false
	}
	deprecated := sema.StandardClassIDs().Annotations.Deprecated
	for _, a := range callableAnnotations(c) {
		if a.ClassId != deprecated {
			continue
		}
		for _, x := range a.Arguments {
			if x.Name.String() == "level" && x.Value.Kind == sema.ConstEnum && x.Value.Name.String() == "HIDDEN" {
				return true
			}
		}
	}
	return false
}

// packageConflictsWithClassifierChecker is FirPackageConflictsWithClassifierChecker.
func packageConflictsWithClassifierChecker(ctx *Context, r *Reporter) {
	current := ctx.File.Package
	for {
		parent, ok := current.Parent()
		if !ok {
			return
		}
		name := current.ShortName()
		current = parent
		classId := sema.TopLevelClassId(parent, name)
		symbol, ok := ctx.classLike(classId)
		if !ok {
			continue
		}
		if o := symbol.Data().Origin; o.Kind != sema.OriginSource || o.Session != ctx.Session {
			continue
		}
		r.Report(ctx.File.PackageSource, "PACKAGE_CONFLICTS_WITH_CLASSIFIER", classId.FqName().String())
	}
}

// jvmConflictsChecker is FirJvmConflictsChecker.
func jvmConflictsChecker(ctx *Context, d *DeclNode, r *Reporter) {
	if _, ok := isRegularClassDecl(d.Decl); !ok {
		return
	}
	class, ok := d.Class()
	if !ok || class.ClassId().IsLocal() || ctx.R.ClassStatus(class).Has(sema.StatusExpect) {
		return
	}
	provider := ctx.R.Session(ctx.Session).Providers.JavaSources
	if provider == nil {
		return
	}
	java, ok := provider.ClassLike(class.ClassId())
	if !ok {
		return
	}
	r.Report(d.Decl.Source, "CLASSIFIER_REDECLARATION", "\n"+resolver.RenderClassSymbol(ctx.R, ctx.Session, class)+"\n"+resolver.RenderClassSymbol(ctx.R, ctx.Session, java))
}
