package checkers

// Port of crates/kestrel_resolve/src/checkers/declaration/value_class (kotlinc 2.4.21
// FirJvmInlineApplicabilityChecker, FirValueClassDeclarationChecker).

import (
	"slices"
	"sort"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

var jvmInlineClassId = sema.ParseClassId("kotlin/jvm/JvmInline")

func jvmInlineAnnotation(ctx *Context, d *DeclNode) (sema.ExprId, bool) {
	return declAnnotationOfClass(ctx, d.Arena, d.Decl.Annotations, jvmInlineClassId)
}

func primaryConstructorDeclId(d *DeclNode, k *hir.ClassDecl) (sema.DeclId, bool) {
	for _, id := range k.Declarations {
		if c, ok := d.Arena.Decl(id).Kind.(*hir.ConstructorDecl); ok && c.IsPrimary {
			return id, true
		}
	}
	return 0, false
}

// jvmInlineApplicabilityChecker is FirJvmInlineApplicabilityChecker.
func jvmInlineApplicabilityChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := isRegularClassDecl(d.Decl)
	if !ok {
		return
	}
	isValue := d.Decl.Modifiers.Has(hir.ModValue)
	if a, ok := jvmInlineAnnotation(ctx, d); ok {
		if !isValue {
			r.Report(d.Arena.Expr(a).Source, "JVM_INLINE_WITHOUT_VALUE_CLASS")
		}
		return
	}
	if c, ok := d.Class(); !isValue || (ok && ctx.R.ClassStatus(c).Has(sema.StatusExpect)) || k.ClassKind != sema.KindClass {
		return
	}
	if supports(ctx, FeatureFullValueClasses) {
		return
	}
	if id, ok := primaryConstructorDeclId(d, k); ok {
		if c, ok := d.Arena.Decl(id).Kind.(*hir.ConstructorDecl); ok && len(c.ValueParameters) == 1 {
			r.Report(d.Decl.Source, "VALUE_CLASS_WITHOUT_JVM_INLINE_ANNOTATION")
		}
	}
}

type namedParam struct {
	name sema.Name
	id   sema.DeclId
}

// valueClassDeclarationChecker is FirValueClassDeclarationChecker.
func valueClassDeclarationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := isRegularClassDecl(d.Decl)
	if !ok {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	status := ctx.R.ClassStatus(class)
	if k.ClassKind != sema.KindClass || !(status.Has(sema.StatusValueClass) || status.Has(sema.StatusInline)) || supports(ctx, FeatureFullValueClasses) {
		return
	}
	const prefix = "Value"
	source := d.Decl.Source
	if status.Has(sema.StatusInner) || k.ClassId.IsLocal() {
		r.Report(source, "VALUE_CLASS_NOT_TOP_LEVEL")
	}
	if status.Modality != sema.Final {
		r.Report(source, "VALUE_CLASS_NOT_FINAL", prefix)
	}
	if supers, ok := class.Data().Supertypes.Get(); ok && len(supers) == len(k.SuperTypes) {
		for i, ref := range k.SuperTypes {
			tr := d.Arena.TypeRef(ref)
			if _, implicit := tr.Kind.(*hir.ImplicitBuiltinTypeRef); implicit || supers[i].IsError() {
				continue
			}
			s, ok := regularClassOf(ctx, fullyExpanded(ctx, supers[i]))
			if !ok {
				continue
			}
			if kind, ok := ctx.R.ClassKind(s); ok && kind == sema.KindInterface {
				continue
			}
			r.Report(tr.Source, "VALUE_CLASS_CANNOT_EXTEND_CLASSES", prefix)
		}
	}
	if isSubtypeOfCloneable(ctx, class) {
		r.Report(source, "VALUE_CLASS_CANNOT_BE_CLONEABLE")
	}
	primaryId, hasPrimary := primaryConstructorDeclId(d, k)
	var primaryParameters []namedParam
	if hasPrimary {
		if c, ok := d.Arena.Decl(primaryId).Kind.(*hir.ConstructorDecl); ok {
			for _, p := range c.ValueParameters {
				primaryParameters = append(primaryParameters, namedParam{d.Arena.Decl(p).Name, p})
			}
		}
	}
	hasParameterNamed := func(n sema.Name) bool {
		return slices.ContainsFunc(primaryParameters, func(p namedParam) bool { return p.name == n })
	}
	var primaryProperties []namedParam
	for _, m := range k.Declarations {
		member := d.Arena.Decl(m)
		switch mk := member.Kind.(type) {
		case *hir.ClassDecl:
			if !mk.IsAnonymousObject && member.Modifiers.Has(hir.ModInner) {
				r.Report(member.Source, "INNER_CLASS_INSIDE_VALUE_CLASS", prefix)
			}
		case *hir.PropertyDecl:
			isFake := !member.Source.IsReal()
			switch {
			case hasParameterNamed(member.Name) && isFake:
				primaryProperties = append(primaryProperties, namedParam{member.Name, m})
			case mk.Delegate != nil:
				if e, ok := codeRoot(ctx, d.Arena, *mk.Delegate); ok {
					r.Report(e.Expr.Source, "DELEGATED_PROPERTY_INSIDE_VALUE_CLASS")
				}
			case !isFake:
				s := ctx.SymbolOf(d.Arena, m)
				if s.Kind != resolver.DeclCallable {
					continue
				}
				if propertyHasBackingField(ctx, d.Arena, mk, s.Callable, resolver.CallableStatus(ctx.R, s.Callable)) {
					r.Report(member.Source, "PROPERTY_WITH_BACKING_FIELD_INSIDE_VALUE_CLASS")
				}
			}
		}
	}
	checkValueClassDelegateFields(ctx, d, k, primaryParameters, r)
	checkReservedMembers(ctx, d, class, r)
	var primaryDecl *hir.Decl
	if hasPrimary {
		primaryDecl = d.Arena.Decl(primaryId)
	}
	if primaryDecl == nil || !primaryDecl.Source.IsReal() || primaryDecl.Source.Src.IsNone() {
		r.Report(source, "ABSENCE_OF_PRIMARY_CONSTRUCTOR_FOR_VALUE_CLASS", "value")
		return
	}
	var names []sema.Name
	for _, p := range primaryParameters {
		if !slices.Contains(names, p.name) {
			names = append(names, p.name)
		}
	}
	sort.Slice(names, func(i, j int) bool { return names[i].String() < names[j].String() })
	if len(names) != 1 {
		valueModifier, hasValueModifier := modifierKeyword(ctx, source, syntax.VALUE_KEYWORD)
		_, hasJvmInline := jvmInlineAnnotation(ctx, d)
		if len(names) > 1 && !hasJvmInline && hasValueModifier {
			r.Report(valueModifier, "UNSUPPORTED_FEATURE", "The feature \"full value classes\" is experimental and should be enabled explicitly. This can be done by supplying the compiler argument '-XXLanguage:+FullValueClasses', but note that no stability guarantees are provided.")
		} else {
			p := prefix
			if ctx.Settings.CompilerBefore(2, 4, 0) {
				p = "Inline"
			}
			r.Report(primaryDecl.Source, "INLINE_CLASS_CONSTRUCTOR_WRONG_PARAMETERS_SIZE", p)
		}
		return
	}
	isFinal := status.Modality == sema.Final
	var seen []sema.Name
	ids := sema.StandardClassIDs()
	for i := len(primaryParameters) - 1; i >= 0; i-- {
		name, p := primaryParameters[i].name, primaryParameters[i].id
		if slices.Contains(seen, name) {
			continue
		}
		seen = append(seen, name)
		parameter := d.Arena.Decl(p)
		vp, ok := parameter.Kind.(*hir.ValueParameterDecl)
		if !ok {
			continue
		}
		var property *hir.Decl
		for j := len(primaryProperties) - 1; j >= 0; j-- {
			if primaryProperties[j].name == name {
				property = d.Arena.Decl(primaryProperties[j].id)
				break
			}
		}
		typeRefSource := d.Arena.TypeRef(vp.TypeRef).Source
		var ty sema.TypeId
		if s := ctx.SymbolOf(d.Arena, p); s.Kind == resolver.DeclCallable {
			ty, _ = s.Callable.Data().ReturnType.Get()
		}
		notFinalReadOnly := true
		if property != nil {
			pp, isProp := property.Kind.(*hir.PropertyDecl)
			isVal := isProp && !pp.IsVar
			_, hasOpen := modifierKeyword(ctx, parameter.Source, syntax.OPEN_KEYWORD)
			notFinalReadOnly = vp.IsVararg || !isVal || hasOpen
		}
		if isFinal && notFinalReadOnly {
			r.Report(parameter.Source, "VALUE_CLASS_CONSTRUCTOR_NOT_FINAL_READ_ONLY_PARAMETER", prefix)
			continue
		}
		if ty == 0 || ty.IsError() {
			continue
		}
		expanded := fullyExpanded(ctx, ty)
		if id := expanded.ClassId(); !expanded.IsMarkedNullable() && id != 0 && (id == ids.Unit || id == ids.Nothing) {
			r.Report(typeRefSource, "VALUE_CLASS_HAS_INAPPLICABLE_PARAMETER_TYPE", id.String(), prefix)
			continue
		}
		switch rec, ok := valueClassRecursionType(ctx, ty, &[]sema.TypeId{}); {
		case ok && rec == recursionPlain:
			r.Report(typeRefSource, "VALUE_CLASS_CANNOT_BE_RECURSIVE")
		case ok:
			r.ReportDeprecation(typeRefSource, "VALUE_CLASS_CANNOT_BE_RECURSIVE_VIA_TYPE_PARAMETERS", ctx.Language())
		}
	}
}

func isCloneableId(id sema.ClassId) bool {
	s := id.FqName().String()
	return s == "kotlin.Cloneable" || s == "java.lang.Cloneable"
}

// isSubtypeOfCloneable: the class or one of its transitive supertypes is Cloneable.
func isSubtypeOfCloneable(ctx *Context, class sema.ClassSymbol) bool {
	var visited []sema.ClassId
	stack := []sema.ClassSymbol{class}
	for len(stack) > 0 {
		c := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if slices.Contains(visited, c.ClassId()) {
			continue
		}
		visited = append(visited, c.ClassId())
		if isCloneableId(c.ClassId()) {
			return true
		}
		supers, ok := c.Data().Supertypes.Get()
		if !ok {
			continue
		}
		for _, t := range supers {
			if t.IsError() {
				continue
			}
			id := fullyExpanded(ctx, t).LowerBoundIfFlexible().ClassId()
			if id == 0 {
				continue
			}
			if isCloneableId(id) {
				return true
			}
			if s, ok := ctx.classLike(id); ok {
				stack = append(stack, s)
			}
		}
	}
	return false
}

func checkValueClassDelegateFields(ctx *Context, d *DeclNode, k *hir.ClassDecl, primary []namedParam, r *Reporter) {
	var symbols []sema.CallableSymbol
	for _, p := range primary {
		if s := ctx.SymbolOf(d.Arena, p.id); s.Kind == resolver.DeclCallable {
			symbols = append(symbols, s.Callable)
		}
	}
	for _, m := range k.Declarations {
		field := d.Arena.Decl(m)
		if field.Origin != hir.OriginDelegateField {
			continue
		}
		f, ok := field.Kind.(*hir.FieldDecl)
		if !ok {
			continue
		}
		root, ok := codeRoot(ctx, d.Arena, f.Initializer)
		if !ok {
			continue
		}
		if s := resolvedCallable(root); s != 0 && slices.Contains(symbols, s) {
			continue
		}
		r.Report(d.Arena.TypeRef(f.TypeRef).Source, "VALUE_CLASS_CANNOT_IMPLEMENT_INTERFACE_BY_DELEGATION")
	}
}

func checkReservedMembers(ctx *Context, d *DeclNode, class sema.ClassSymbol, r *Reporter) {
	phase := ctx.Bodies.Phase()
	if phase == nil || classReachesItself(ctx, class) {
		return
	}
	scope := phase.ScopeSession(ctx.Session).UnsubstitutedScope(class)
	for _, reserved := range []string{"box", "unbox", "equals", "hashCode"} {
		var found []sema.CallableSymbol
		scope.ProcessFunctionsByName(sema.NewName(reserved), func(f sema.CallableSymbol) { found = append(found, f) })
		for _, f := range found {
			function := memberscope.UnwrapFakeOverrides(f)
			if memberscope.Status(function).Modality == sema.Abstract {
				continue
			}
			containing := memberscope.ContainingClassLookupTag(function)
			if containing == 0 {
				continue
			}
			if containing == class.ClassId() {
				o := function.Data().Origin
				if o.Kind != sema.OriginSource {
					continue
				}
				src := ctx.R.HirFile(o.File).Arena.Decl(o.Decl).Source
				if src.IsReal() && o.File == ctx.File.Id {
					r.Report(src, "RESERVED_MEMBER_INSIDE_VALUE_CLASS", reserved)
				}
			} else if c, ok := ctx.classLike(containing); ok {
				if kind, ok := ctx.R.ClassKind(c); ok && kind == sema.KindInterface {
					r.Report(d.Decl.Source, "RESERVED_MEMBER_FROM_INTERFACE_INSIDE_VALUE_CLASS", c.ClassId().ShortName().String(), reserved)
				}
			}
		}
	}
}

type valueRecursion uint8

const (
	recursionPlain valueRecursion = iota
	recursionViaTypeParameters
)

func inlineClassParameterTypes(ctx *Context, class sema.ClassSymbol) ([]sema.TypeId, bool) {
	if !ctx.R.ClassStatus(class).Has(sema.StatusValueClass) || class.Data().Origin.Kind != sema.OriginSource {
		return nil, false
	}
	primary := primaryConstructorOf(ctx, class)
	if primary == 0 {
		return nil, false
	}
	sig, ok := primary.Data().Signature.Get()
	if !ok || sig == nil || len(sig.ValueParameters) != 1 {
		return nil, false
	}
	return []sema.TypeId{sig.ValueParameters[0].Type}, true
}

// valueClassRecursionType is getValueClassTypeRecursionType.
func valueClassRecursionType(ctx *Context, t sema.TypeId, visited *[]sema.TypeId) (valueRecursion, bool) {
	if t.IsError() {
		return 0, false
	}
	expanded := fullyExpanded(ctx, t)
	class, ok := regularClassOf(ctx, expanded)
	expected := recursionPlain
	if !ok {
		l := expanded.LowerBoundIfFlexible()
		if l.Kind() != sema.KTypeParameter {
			return 0, false
		}
		bounds, ok := l.Value().Param.Data().Bounds.Get()
		if !ok || len(bounds) != 1 {
			return 0, false
		}
		if class, ok = regularClassOf(ctx, fullyExpanded(ctx, bounds[0])); !ok {
			return 0, false
		}
		expected = recursionViaTypeParameters
	}
	params, ok := inlineClassParameterTypes(ctx, class)
	if !ok {
		return 0, false
	}
	if slices.Contains(*visited, t) {
		return expected, true
	}
	*visited = append(*visited, t)
	has := false
	for _, p := range params {
		if _, ok := valueClassRecursionType(ctx, p, visited); ok {
			has = true
			break
		}
	}
	*visited = slices.DeleteFunc(*visited, func(x sema.TypeId) bool { return x == t })
	return expected, has
}
