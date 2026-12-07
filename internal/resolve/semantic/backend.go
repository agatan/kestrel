package semantic

import (
	"sort"
	"strings"
	"unicode"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/body"
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
	api "github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

var _ api.Backend = (*FileSemantic)(nil)

// headerTypeReference is the type of a type reference outside bodies: header type refs are not
// kept resolved, their types are in the declared symbols, nested arguments found by position.
func (s *FileSemantic) headerTypeReference(node NodeID) (sema.TypeId, bool) {
	t := s.tree
	if t.Kind(node) != TYPE_REFERENCE {
		return 0, false
	}
	countKind := func(list NodeID, k Kind, until NodeID) (int, bool) {
		i := 0
		for _, c := range children(t, list) {
			if t.Kind(c) != k {
				continue
			}
			if c == until {
				return i, true
			}
			i++
		}
		return 0, false
	}
	var path []int
	root := node
	for {
		p, ok := t.ParentOK(root)
		if !ok {
			return 0, false
		}
		var index int
		var functionType NodeID
		switch t.Kind(p) {
		case TYPE_PROJECTION:
			list, ok := t.ParentOK(p)
			if !ok {
				return 0, false
			}
			i, ok := countKind(list, TYPE_PROJECTION, p)
			if !ok {
				return 0, false
			}
			if functionType, ok = t.ParentOK(list); !ok {
				return 0, false
			}
			index = i
		case FUNCTION_TYPE_RECEIVER:
			if functionType, ok = t.ParentOK(p); !ok {
				return 0, false
			}
		case VALUE_PARAMETER:
			list, ok := t.ParentOK(p)
			if !ok {
				return 0, false
			}
			f, ok := t.ParentOK(list)
			if !ok || t.Kind(f) != FUNCTION_TYPE {
				goto done
			}
			receiver := 0
			if _, ok := childOfKind(t, f, FUNCTION_TYPE_RECEIVER); ok {
				receiver = 1
			}
			i, ok := countKind(list, VALUE_PARAMETER, p)
			if !ok {
				return 0, false
			}
			index, functionType = receiver+i, f
		case FUNCTION_TYPE:
			receiver := 0
			if _, ok := childOfKind(t, p, FUNCTION_TYPE_RECEIVER); ok {
				receiver = 1
			}
			params := 0
			if l, ok := childOfKind(t, p, VALUE_PARAMETER_LIST); ok {
				for _, c := range children(t, l) {
					if t.Kind(c) == VALUE_PARAMETER {
						params++
					}
				}
			}
			index, functionType = receiver+params, p
		default:
			goto done
		}
		path = append(path, index)
		up := functionType
		for k := t.Kind(up); k == USER_TYPE || k == NULLABLE_TYPE || k == FUNCTION_TYPE; k = t.Kind(up) {
			if up, ok = t.ParentOK(up); !ok {
				return 0, false
			}
		}
		if t.Kind(up) != TYPE_REFERENCE {
			return 0, false
		}
		root = up
	}
done:
	owner, ok := t.ParentOK(root)
	if !ok {
		return 0, false
	}
	var ty sema.TypeId
	switch t.Kind(owner) {
	case FUN, PROPERTY:
		sym, ok := s.Declaration(owner)
		if !ok {
			return 0, false
		}
		isReceiver := false
		for _, c := range children(t, owner) {
			if t.Kind(c) == IDENTIFIER {
				break
			}
			if c == root {
				isReceiver = true
			}
		}
		var h api.TypeHandle
		if isReceiver {
			h, ok = s.ReceiverType(sym)
		} else {
			h, ok = s.ReturnType(sym)
		}
		if !ok {
			return 0, false
		}
		ty = sema.TypeId(h)
	case VALUE_PARAMETER, TYPEALIAS:
		sym, ok := s.Declaration(owner)
		if !ok {
			return 0, false
		}
		h, ok := s.ReturnType(sym)
		if !ok {
			return 0, false
		}
		ty = sema.TypeId(h)
	case SUPER_TYPE_ENTRY, DELEGATED_SUPER_TYPE_ENTRY, CONSTRUCTOR_CALLEE:
		entry := owner
		if t.Kind(owner) == CONSTRUCTOR_CALLEE {
			if entry, ok = t.ParentOK(owner); !ok {
				return 0, false
			}
		}
		list, ok := t.ParentOK(entry)
		if !ok {
			return 0, false
		}
		index, found := 0, false
		for _, c := range children(t, list) {
			if k := t.Kind(c); k == SUPER_TYPE_ENTRY || k == DELEGATED_SUPER_TYPE_ENTRY || k == SUPER_TYPE_CALL_ENTRY {
				if c == entry {
					found = true
					break
				}
				index++
			}
		}
		if !found {
			return 0, false
		}
		classNode, ok := t.ParentOK(list)
		if !ok {
			return 0, false
		}
		class, ok := s.Declaration(classNode)
		if !ok {
			return 0, false
		}
		sup := s.Supertypes(class)
		if index >= len(sup) {
			return 0, false
		}
		ty = sema.TypeId(sup[index])
	default:
		return 0, false
	}
	for i := len(path) - 1; i >= 0; i-- {
		expanded := s.types().FullyExpandedType(ty.LowerBoundIfFlexible())
		d := expanded.Value()
		if d.Kind != sema.KClass {
			return 0, false
		}
		args := d.Args()
		if path[i] >= len(args) {
			return 0, false
		}
		var ok bool
		if ty, ok = args[path[i]].TypeOrNone(); !ok {
			return 0, false
		}
	}
	return ty, true
}

func visibility(v sema.Visibility) api.Visibility {
	switch v {
	case sema.Public:
		return api.Public
	case sema.Protected, sema.ProtectedAndPackage:
		return api.Protected
	case sema.Internal:
		return api.Internal
	case sema.Private:
		return api.Private
	case sema.PrivateToThis:
		return api.PrivateToThis
	case sema.LocalVisibility:
		return api.Local
	}
	return api.UnknownVisibility
}

func modality(m sema.Modality) api.Modality {
	switch m {
	case sema.Open:
		return api.Open
	case sema.Abstract:
		return api.Abstract
	case sema.Sealed:
		return api.Sealed
	}
	return api.Final
}

func modifiers(st sema.Status) api.Modifiers {
	return api.Modifiers{
		IsOverride: st.Has(sema.StatusOverride), IsSuspend: st.Has(sema.StatusSuspend), IsInline: st.Has(sema.StatusInline),
		IsOperator: st.Has(sema.StatusOperator), IsInfix: st.Has(sema.StatusInfix), IsData: st.Has(sema.StatusData),
		IsVar: st.Has(sema.StatusIsVar), IsConst: st.Has(sema.StatusConst), IsLateinit: st.Has(sema.StatusLateinit),
		IsInner: st.Has(sema.StatusInner), IsCompanion: st.Has(sema.StatusCompanion), IsExternal: st.Has(sema.StatusExternal),
		IsExpect: st.Has(sema.StatusExpect), IsActual: st.Has(sema.StatusActual), IsValue: st.Has(sema.StatusValueClass),
		IsFunInterface: st.Has(sema.StatusFunInterface), IsStatic: st.Has(sema.StatusStatic),
	}
}

func origin(o sema.Origin) api.SymbolOrigin {
	switch o.Kind {
	case sema.OriginLibrary:
		return api.OriginLibrary
	case sema.OriginJava:
		return api.OriginJavaLibrary
	case sema.OriginJavaSource:
		return api.OriginJavaSource
	case sema.OriginBuiltIns:
		return api.OriginBuiltIns
	case sema.OriginSynthetic:
		return api.OriginSynthetic
	case sema.OriginPlugin:
		return api.OriginPlugin
	}
	return api.OriginSource
}

// callableFqName is SymbolInfo.FqName of a callable (short: its short name).
func callableFqName(id sema.CallableId, short bool) string {
	name := id.Name.String()
	if short {
		return name
	}
	if id.Class != 0 {
		return id.Class.FqName().String() + "." + name
	}
	if pkg := id.Package.String(); pkg != "" {
		return pkg + "." + name
	}
	return name
}

// callableIDString is SymbolInfo.ID of a callable.
func callableIDString(id sema.CallableId, short bool) string {
	name := id.Name.String()
	if short {
		return name
	}
	if id.Class != 0 {
		return id.Class.String() + "." + name
	}
	if pkg := id.Package.String(); pkg != "" {
		return strings.ReplaceAll(pkg, ".", "/") + "/" + name
	}
	return name
}

func isLocalCallable(d *sema.CallableData) bool {
	return d.Origin.Kind == sema.OriginLocal || d.Kind == sema.CallableLocalVariable || d.Kind == sema.CallableAnonymousFunction
}

func hasShortFqName(d *sema.CallableData) bool {
	return isLocalCallable(d) || d.Kind == sema.CallableValueParameter
}

func callableSymbolKind(d *sema.CallableData) api.SymbolKind {
	switch d.Kind {
	case sema.CallableFunction:
		return api.KindFunction
	case sema.CallablePropertyAccessor:
		return api.KindPropertyAccessor
	case sema.CallableConstructor:
		return api.KindConstructor
	case sema.CallableProperty:
		return api.KindProperty
	case sema.CallableField:
		return api.KindField
	case sema.CallableEnumEntry:
		return api.KindEnumEntry
	case sema.CallableLocalVariable:
		return api.KindLocalVariable
	case sema.CallableValueParameter:
		return api.KindValueParameter
	case sema.CallableAnonymousFunction:
		return api.KindAnonymousFunction
	}
	return api.KindJavaSyntheticProperty
}

func classSymbolKind(d *sema.ClassData) api.SymbolKind {
	switch d.Like.Tag {
	case sema.LikeTypeAlias:
		return api.KindTypeAlias
	case sema.LikeAnonymousObject:
		return api.KindAnonymousObject
	}
	switch d.Like.Class {
	case sema.KindInterface:
		return api.KindInterface
	case sema.KindEnumClass:
		return api.KindEnumClass
	case sema.KindEnumEntry:
		return api.KindAnonymousObject
	case sema.KindAnnotationClass:
		return api.KindAnnotationClass
	case sema.KindObject:
		return api.KindObject
	}
	return api.KindClass
}

func (s *FileSemantic) ExplicitAPIModeActive() bool {
	return s.phase.R.Session(s.session).Language.ExplicitApiModeActive()
}

func (s *FileSemantic) IsPackageReference(node NodeID) bool {
	if r, ok := s.exprs.get(node); ok {
		q, ok := s.arena(r.b).Expr(r.e).Kind.(*hir.ResolvedQualifierExpr)
		return ok && q.Q.Symbol == 0 && q.Q.ClassId == 0
	}
	// The package part of a package-qualified call (`kotlin.run { }`) has no FIR expression;
	// its reference resolves to a KaPackageSymbol.
	t := s.tree
	if k := t.Kind(node); k != REFERENCE_EXPRESSION && k != DOT_QUALIFIED_EXPRESSION {
		return false
	}
	text := strings.Map(func(r rune) rune {
		if unicode.Is(unicode.White_Space, r) {
			return -1
		}
		return r
	}, t.Str(node))
	if text == "" {
		return false
	}
	for _, p := range strings.Split(text, ".") {
		if p == "" {
			return false
		}
		for _, c := range p {
			if !(isRustAlphanumeric(c) || c == '_' || c == '`') {
				return false
			}
		}
	}
	return s.phase.R.HasPackage(s.session, sema.ParseFqName(strings.ReplaceAll(text, "`", "")))
}

func isRustAlphanumeric(r rune) bool {
	return unicode.In(r, unicode.L, unicode.Nl, unicode.Other_Alphabetic, unicode.Nd, unicode.No)
}

func (s *FileSemantic) TypeAbbreviation(ty api.TypeHandle) (api.TypeHandle, bool) {
	a := sema.TypeId(ty).Attrs()
	if a == nil || a.Abbreviation == 0 {
		return 0, false
	}
	return api.TypeHandle(a.Abbreviation), true
}

func (s *FileSemantic) ExpressionType(node NodeID) (api.TypeHandle, bool) {
	if r, ok := s.exprs.get(node); ok {
		// FIR resolved qualifiers can carry Unit as their cone type even when used as an
		// object value: the Analysis API exposes the accessed object's default type.
		expr := s.arena(r.b).Expr(r.e)
		if q, ok := expr.Kind.(*hir.ResolvedQualifierExpr); ok && q.Q.AccessedObject != 0 {
			return api.TypeHandle(memberscope.DefaultType(q.Q.AccessedObject)), true
		}
		if expr.Ty != 0 {
			return api.TypeHandle(expr.Ty), true
		}
	} else if r, ok := s.desugared.get(node); ok {
		if q, ok := s.arena(r.b).Expr(r.e).Kind.(*hir.ResolvedQualifierExpr); ok && q.Q.AccessedObject != 0 {
			return api.TypeHandle(memberscope.DefaultType(q.Q.AccessedObject)), true
		}
	}
	t := s.tree
	switch t.Kind(node) {
	case PARENTHESIZED, ANNOTATED_EXPRESSION, LABELED_EXPRESSION:
		ex := expressionChildren(t, node)
		if len(ex) == 0 {
			return 0, false
		}
		return s.ExpressionType(ex[len(ex)-1])
	}
	// The selector of `a.b` / `a?.b` has the type of the qualified expression.
	p, ok := t.ParentOK(node)
	if !ok {
		return 0, false
	}
	if k := t.Kind(p); k == DOT_QUALIFIED_EXPRESSION || k == SAFE_ACCESS_EXPRESSION {
		if sel, ok := nthExpressionChild(t, p, 1); ok && sel == node {
			return s.ExpressionType(p)
		}
	}
	return 0, false
}

func (s *FileSemantic) Call(node NodeID) (api.CallInfo, bool) {
	if info, ok := s.equalityOperatorCall(node); ok {
		return info, true
	}
	// On a function-valued callee name the Analysis API resolves the variable access; the
	// enclosing call expression resolves its implicit invoke.
	t := s.tree
	if t.Kind(node) == REFERENCE_EXPRESSION {
		if parent, ok := parentOfKind(t, node, CALL_EXPRESSION); ok {
			if r, ok := s.callExpr(parent); ok {
				if c, ok := s.arena(r.b).Expr(r.e).Kind.(*hir.Call); ok && c.IsImplicitInvoke && c.ExplicitReceiver != 0 {
					recv := s.unwrapCall(r.b, c.ExplicitReceiver)
					if _, ok := s.arena(r.b).Expr(recv).Kind.(*hir.QualifiedAccess); ok {
						return s.callInfo(node, exprRef{r.b, recv})
					}
				}
			}
		}
	}
	r, ok := s.callExpr(node)
	if !ok {
		return api.CallInfo{}, false
	}
	return s.callInfo(node, r)
}

func (s *FileSemantic) ForLoopCalls(node NodeID) []api.CallInfo {
	t := s.tree
	if t.Kind(node) != FOR {
		return nil
	}
	lr, ok := childOfKind(t, node, LOOP_RANGE)
	if !ok {
		return nil
	}
	rng, ok := nthExpressionChild(t, lr, 0)
	if !ok {
		return nil
	}
	root, ok := s.desugared.get(node)
	if !ok {
		return nil
	}
	arena := s.arena(root.b)
	var out []api.CallInfo
	body.Walk(arena, root.e, func(e sema.ExprId) {
		expr := arena.Expr(e)
		if expr.Source.Src != sema.Src(rng) || !expr.Source.IsDesugared(sema.DDesugaredForLoop) {
			return
		}
		if info, ok := s.callInfo(node, exprRef{root.b, e}); ok {
			switch s.SymbolInfo(info.Symbol).Name {
			case "iterator", "hasNext", "next":
				out = append(out, info)
			}
		}
	})
	return out
}

func (s *FileSemantic) PropertyDelegateCalls(node NodeID) []api.CallInfo {
	t := s.tree
	if t.Kind(node) == PROPERTY_DELEGATE {
		e, ok := nthExpressionChild(t, node, 0)
		if !ok {
			return nil
		}
		node = e
	}
	// The operator calls are generated with the delegate expression as their fake source.
	var out []api.CallInfo
	for bi := range s.bodies {
		b := uint32(bi)
		arena := s.arena(b)
		body.Walk(arena, s.bodies[bi].Root, func(e sema.ExprId) {
			expr := arena.Expr(e)
			if expr.Source.Src != sema.Src(node) || expr.Source.Kind != sema.SrcDesugared {
				return
			}
			switch expr.Source.D {
			case sema.DDelegatedPropertyGetter, sema.DDelegatedPropertySetter, sema.DDelegatedPropertyDelegateExpression:
			default:
				return
			}
			if _, ok := expr.Kind.(*hir.Call); !ok {
				return
			}
			if info, ok := s.callInfo(node, exprRef{b, e}); ok {
				switch s.SymbolInfo(info.Symbol).Name {
				case "provideDelegate", "getValue", "setValue":
					out = append(out, info)
				}
			}
		})
	}
	return out
}

func (s *FileSemantic) IsExhaustiveWhen(node NodeID) bool {
	r, ok := s.exprs.get(node)
	if !ok {
		return false
	}
	w, ok := s.arena(r.b).Expr(r.e).Kind.(*hir.When)
	return ok && w.Exhaustiveness != nil && w.Exhaustiveness.IsExhaustive()
}

func resolvedRef(r *hir.Reference) (api.SymbolHandle, bool) {
	var sym hir.ResolvedSymbol
	switch r.Kind {
	case hir.RefResolvedNamed:
		sym = r.ResolvedSymbol
	case hir.RefResolvedError:
		sym = r.ResolvedError.Symbol
	default:
		return api.SymbolHandle{}, false
	}
	if sym.Kind == hir.SymCallable {
		return api.CallableHandle(uint32(memberscope.UnwrapSubstitutionOverrides(sym.Callable))), true
	}
	return symHandle(sym), true
}

func (s *FileSemantic) Reference(node NodeID) (api.SymbolHandle, bool) {
	if p, ok := s.argumentNameParameter(node); ok {
		return p, true
	}
	// The access whose source is the node, then the expression owning the callee reference.
	if r, ok := s.exprs.get(node); ok {
		arena := s.arena(r.b)
		x := r.e
		for {
			sc, ok := arena.Expr(x).Kind.(*hir.SmartCast)
			if !ok {
				break
			}
			x = sc.Original
		}
		switch k := arena.Expr(x).Kind.(type) {
		case *hir.ResolvedQualifierExpr:
			if k.Q.Symbol == 0 {
				return api.SymbolHandle{}, false
			}
			return api.ClassHandle(uint32(k.Q.Symbol)), true
		case *hir.QualifiedAccess:
			if h, ok := resolvedRef(&k.Callee); ok {
				return h, true
			}
		case *hir.CallableReference:
			if h, ok := resolvedRef(&k.Callee); ok {
				return h, true
			}
		}
	}
	// The callee name of an implicit invoke (`f(x)` with a variable `f`): the variable.
	t := s.tree
	if call, ok := parentOfKind(t, node, CALL_EXPRESSION); ok {
		if first, ok := nthExpressionChild(t, call, 0); ok && first == node {
			if r, ok := s.callExpr(call); ok {
				arena := s.arena(r.b)
				if c, ok := arena.Expr(r.e).Kind.(*hir.Call); ok && c.IsImplicitInvoke && c.ExplicitReceiver != 0 {
					recv := s.unwrapCall(r.b, c.ExplicitReceiver)
					if callee, ok := calleeOf(arena.Expr(recv).Kind); ok {
						return resolvedRef(callee)
					}
					return api.SymbolHandle{}, false
				}
			}
		}
	}
	if r, ok := s.callees.get(node); ok {
		if callee, ok := calleeOf(s.arena(r.b).Expr(r.e).Kind); ok {
			if h, ok := resolvedRef(callee); ok {
				return h, true
			}
		}
	}
	// A name whose reference has no source of its own (selectors, assignment targets).
	r, ok := s.callExpr(node)
	if !ok {
		return api.SymbolHandle{}, false
	}
	if callee, ok := calleeOf(s.arena(r.b).Expr(r.e).Kind); ok {
		return resolvedRef(callee)
	}
	return api.SymbolHandle{}, false
}

func (s *FileSemantic) Declaration(node NodeID) (api.SymbolHandle, bool) {
	if h, ok := s.decls.get(node); ok {
		return h, true
	}
	// A lambda's symbol is on its LAMBDA_EXPRESSION or its FUNCTION_LITERAL.
	t := s.tree
	switch t.Kind(node) {
	case LAMBDA_EXPRESSION:
		if f, ok := childOfKind(t, node, FUNCTION_LITERAL); ok {
			return s.decls.get(f)
		}
	case FUNCTION_LITERAL:
		if p, ok := t.ParentOK(node); ok {
			return s.decls.get(p)
		}
	case OBJECT_LITERAL:
		if o, ok := childOfKind(t, node, OBJECT_DECLARATION); ok {
			return s.decls.get(o)
		}
	}
	return api.SymbolHandle{}, false
}

func (s *FileSemantic) SmartCast(node NodeID) (api.SmartCastInfo, bool) {
	r, ok := s.exprs.get(node)
	if !ok {
		return api.SmartCastInfo{}, false
	}
	arena := s.arena(r.b)
	sc, ok := arena.Expr(r.e).Kind.(*hir.SmartCast)
	if !ok {
		return api.SmartCastInfo{}, false
	}
	orig := arena.Expr(sc.Original).Ty
	if orig == 0 {
		return api.SmartCastInfo{}, false
	}
	return api.SmartCastInfo{OriginalType: api.TypeHandle(orig), SmartCastType: api.TypeHandle(sc.SmartcastType), IsStable: sc.Stability == hir.StableValue}, true
}

func (s *FileSemantic) ThisOwner(node NodeID) (api.ReceiverOwner, bool) {
	r, ok := s.exprs.get(node)
	if !ok {
		return api.ReceiverOwner{}, false
	}
	return boundThis(s.arena(r.b), r.e, false)
}

func (s *FileSemantic) TypeReference(node NodeID) (api.TypeHandle, bool) {
	if t, ok := s.typeRefs.get(node); ok {
		return api.TypeHandle(t), true
	}
	t, ok := s.headerTypeReference(node)
	return api.TypeHandle(t), ok
}

func (s *FileSemantic) Diagnostics() []api.CompilerDiagnostic {
	s.diagnosticsOnce.Do(func() { s.diagnostics = s.computeDiagnostics() })
	return s.diagnostics
}

func (s *FileSemantic) TypeKind(ty api.TypeHandle) api.TypeKind {
	t := sema.TypeId(ty)
	if t.Kind() == sema.KClass {
		if x, ok := s.env().ExpandTypeAlias(t); ok {
			t = x
		}
	}
	d := t.Value()
	switch d.Kind {
	case sema.KClass:
		k := api.TypeKind{Tag: api.TypeClass, FqName: d.Class.FqName().String(), Nullable: d.Nullable}
		for _, p := range d.Args() {
			switch p.Kind {
			case sema.ProjStar:
				k.Arguments = append(k.Arguments, api.TypeArgument{Star: true})
			case sema.ProjIn:
				k.Arguments = append(k.Arguments, api.TypeArgument{Variance: api.In, Type: api.TypeHandle(p.Type)})
			case sema.ProjOut:
				k.Arguments = append(k.Arguments, api.TypeArgument{Variance: api.Out, Type: api.TypeHandle(p.Type)})
			default:
				k.Arguments = append(k.Arguments, api.TypeArgument{Variance: api.Invariant, Type: api.TypeHandle(p.Type)})
			}
		}
		return k
	case sema.KTypeParameter:
		return api.TypeKind{Tag: api.TypeTypeParameter, FqName: d.Param.Name().String(), Nullable: d.Nullable}
	case sema.KFlexible:
		return api.TypeKind{Tag: api.TypeFlexible, Lower: api.TypeHandle(d.Lower), Upper: api.TypeHandle(d.Upper)}
	case sema.KDefinitelyNotNull:
		return api.TypeKind{Tag: api.TypeDefinitelyNotNull, Lower: api.TypeHandle(d.Lower)}
	case sema.KIntersection:
		k := api.TypeKind{Tag: api.TypeIntersection}
		for _, x := range d.Types() {
			k.Types = append(k.Types, api.TypeHandle(x))
		}
		return k
	case sema.KError:
		return api.TypeKind{Tag: api.TypeError}
	}
	return api.TypeKind{Tag: api.TypeOther}
}

func (s *FileSemantic) RenderType(ty api.TypeHandle) string { return sema.RenderType(sema.TypeId(ty)) }

func (s *FileSemantic) IsSubtype(sub, sup api.TypeHandle) bool {
	return s.types().IsSubtypeOfTypes(sema.TypeId(sub), sema.TypeId(sup), false)
}

func (s *FileSemantic) IsSubclassOf(ty api.TypeHandle, fqName string) bool {
	classes := map[sema.ClassId]bool{}
	s.superclasses(sema.TypeId(ty), classes)
	for c := range classes {
		if c.FqName().String() == fqName {
			return true
		}
	}
	return false
}

func (s *FileSemantic) CanBeNull(ty api.TypeHandle) bool {
	return s.types().CanBeNull(sema.TypeId(ty), true)
}

func (s *FileSemantic) WithNullability(ty api.TypeHandle, nullable bool) api.TypeHandle {
	return api.TypeHandle(s.types().WithNullability(sema.TypeId(ty), nullable))
}

func (s *FileSemantic) TypeClass(ty api.TypeHandle) (api.SymbolHandle, bool) {
	t := s.types().FullyExpandedType(sema.TypeId(ty).LowerBoundIfFlexible())
	if t.Kind() == sema.KDefinitelyNotNull {
		t = t.Value().Lower
	}
	if t.Kind() != sema.KClass {
		return api.SymbolHandle{}, false
	}
	c, ok := s.classSymbol(t.Value().Class)
	if !ok {
		return api.SymbolHandle{}, false
	}
	return api.ClassHandle(uint32(c)), true
}

func (s *FileSemantic) ClassType(fqName string) (api.TypeHandle, bool) {
	segments := strings.Split(fqName, ".")
	// The longest package prefix wins (`a.b.C.D`: package `a.b`, class `C.D`).
	for split := len(segments) - 1; split >= 0; split-- {
		pkg := fqNameOf(segments[:split])
		rel := fqNameOf(segments[split:])
		id := sema.NewClassId(pkg, rel, false)
		if c, ok := s.classSymbol(id); ok {
			args := make([]sema.Projection, len(c.Data().TypeParameters))
			return api.TypeHandle(sema.ClassType(id, args, false)), true
		}
	}
	return 0, false
}

func fqNameOf(segments []string) sema.FqName {
	names := make([]sema.Name, len(segments))
	for i, x := range segments {
		names[i] = sema.NewName(x)
	}
	return sema.FqNameOf(names...)
}

func (s *FileSemantic) TopLevelCallables(pkg, name string) []api.SymbolHandle {
	var out []api.SymbolHandle
	for _, c := range s.phase.R.TopLevelCallables(nil, s.session, sema.ParseFqName(pkg), sema.NewName(name)) {
		out = append(out, api.CallableHandle(uint32(c)))
	}
	return out
}

func (s *FileSemantic) SymbolInfo(h api.SymbolHandle) api.SymbolInfo {
	switch h.Kind {
	case api.HandleCallable:
		c := sema.CallableSymbol(h.ID)
		d := c.Data()
		short := hasShortFqName(d)
		st, hasSt := d.Status.Get()
		info := api.SymbolInfo{Kind: callableSymbolKind(d), Name: d.Id.Name.String(), FqName: callableFqName(d.Id, short), ID: callableIDString(d.Id, short),
			Origin: origin(d.Origin), Visibility: api.UnknownVisibility, Modality: api.Final, IsLocal: isLocalCallable(d)}
		if d.DispatchClass != 0 {
			info.ContainingClass, info.HasContainingClass = d.DispatchClass.FqName().String(), true
		}
		if hasSt {
			info.Visibility, info.Modality, info.Modifiers = visibility(st.Visibility), modality(st.Modality), modifiers(st)
		}
		info.Modifiers.IsVararg = d.Kind == sema.CallableValueParameter && s.isVarargParameter(c)
		if sig, ok := d.Signature.Get(); ok && sig.Receiver != 0 {
			info.IsExtension = true
		}
		info.HasStableParameterNames = (d.Kind == sema.CallableFunction || d.Kind == sema.CallableConstructor || d.Kind == sema.CallableAnonymousFunction) &&
			hasSt && st.Has(sema.StatusHasStableParameterNames)
		return info
	case api.HandleClass:
		c := sema.ClassSymbol(h.ID)
		d := c.Data()
		st, hasSt := s.classStatus(c)
		info := api.SymbolInfo{Kind: classSymbolKind(d), Name: d.ClassId.ShortName().String(), FqName: d.ClassId.FqName().String(), ID: d.ClassId.String(),
			Origin: origin(d.Origin), Visibility: api.UnknownVisibility, Modality: api.Final, IsLocal: d.ClassId.IsLocal()}
		if o, ok := d.ClassId.Outer(); ok {
			info.ContainingClass, info.HasContainingClass = o.FqName().String(), true
		}
		if hasSt {
			info.Visibility, info.Modality, info.Modifiers = visibility(st.Visibility), modality(st.Modality), modifiers(st)
		}
		if j := firjava.JavaClassInfo(c); j != nil {
			info.IsNonAbstractSealed = j.IsNonAbstractSealed
		}
		return info
	}
	name := sema.TypeParamId(h.ID).Name().String()
	return api.SymbolInfo{Kind: api.KindTypeParameter, Name: name, FqName: name, ID: name, Origin: api.OriginSource, Visibility: api.Local, Modality: api.Final, IsLocal: true}
}

func (s *FileSemantic) SymbolKind(h api.SymbolHandle) api.SymbolKind {
	switch h.Kind {
	case api.HandleCallable:
		return callableSymbolKind(sema.CallableSymbol(h.ID).Data())
	case api.HandleClass:
		return classSymbolKind(sema.ClassSymbol(h.ID).Data())
	}
	return api.KindTypeParameter
}

func (s *FileSemantic) SymbolFqName(h api.SymbolHandle) string {
	switch h.Kind {
	case api.HandleCallable:
		d := sema.CallableSymbol(h.ID).Data()
		return callableFqName(d.Id, hasShortFqName(d))
	case api.HandleClass:
		return sema.ClassSymbol(h.ID).Data().ClassId.FqName().String()
	}
	return sema.TypeParamId(h.ID).Name().String()
}

func (s *FileSemantic) SymbolVisibility(h api.SymbolHandle) api.Visibility {
	var st sema.Status
	var ok bool
	switch h.Kind {
	case api.HandleCallable:
		st, ok = sema.CallableSymbol(h.ID).Data().Status.Get()
	case api.HandleClass:
		st, ok = s.classStatus(sema.ClassSymbol(h.ID))
	default:
		return api.Local
	}
	if !ok {
		return api.UnknownVisibility
	}
	return visibility(st.Visibility)
}

func (s *FileSemantic) PropertyAccessor(h api.SymbolHandle, setter bool) (api.SymbolHandle, bool) {
	if h.Kind != api.HandleCallable {
		return api.SymbolHandle{}, false
	}
	acc, ok := sema.CallableSymbol(h.ID).Data().Accessors.Get()
	if !ok {
		return api.SymbolHandle{}, false
	}
	x := acc.Getter
	if setter {
		x = acc.Setter
	}
	if x == 0 {
		return api.SymbolHandle{}, false
	}
	return api.CallableHandle(uint32(x)), true
}

func (s *FileSemantic) ValueParameters(h api.SymbolHandle) []api.ParameterInfo {
	if h.Kind != api.HandleCallable {
		return nil
	}
	c := sema.CallableSymbol(h.ID)
	d := c.Data()
	// Lambdas: the parameters of the resolved declaration, including an implicit `it`.
	if d.Kind == sema.CallableAnonymousFunction && d.Origin.Kind == sema.OriginLocal {
		b := s.resolved(d.Origin.File, d.Origin.Body)
		if b == nil {
			return nil
		}
		af, ok := b.Arena.Decl(d.Origin.Decl).Kind.(*hir.AnonymousFunctionDecl)
		if !ok {
			return nil
		}
		var out []api.ParameterInfo
		for _, p := range af.ValueParameters {
			i := p.Idx()
			if i >= len(b.DeclSymbols) || b.DeclSymbols[i].Kind != body.LocalCallable {
				continue
			}
			ps := b.DeclSymbols[i].Callable
			ty, ok := ps.Data().ReturnType.Get()
			if !ok {
				continue
			}
			out = append(out, api.ParameterInfo{Name: b.Arena.Decl(p).Name.String(), Ty: api.TypeHandle(ty), Symbol: api.CallableHandle(uint32(ps)), HasSymbol: true})
		}
		return out
	}
	sig, ok := d.Signature.Get()
	if !ok {
		return nil
	}
	out := make([]api.ParameterInfo, 0, len(sig.ValueParameters))
	for _, p := range sig.ValueParameters {
		info := api.ParameterInfo{Name: p.Name.String(), Ty: api.TypeHandle(p.Type), HasDefaultValue: p.HasDefault, IsNoinline: p.IsNoinline, IsCrossinline: p.IsCrossinline}
		if p.VarargElement != 0 {
			info.VarargElement, info.HasVarargElement = api.TypeHandle(p.VarargElement), true
		}
		if p.Symbol != 0 {
			info.Symbol, info.HasSymbol = api.CallableHandle(uint32(p.Symbol)), true
		}
		out = append(out, info)
	}
	return out
}

func (s *FileSemantic) ReturnType(h api.SymbolHandle) (api.TypeHandle, bool) {
	switch h.Kind {
	case api.HandleCallable:
		c := sema.CallableSymbol(h.ID)
		if t, ok := c.Data().ReturnType.Get(); ok {
			return api.TypeHandle(t), true
		}
		return api.TypeHandle(body.ReturnType(s.phase, c)), true
	case api.HandleClass:
		return api.TypeHandle(memberscope.DefaultType(sema.ClassSymbol(h.ID))), true
	}
	return api.TypeHandle(sema.TypeParameterType(sema.TypeParamId(h.ID), false)), true
}

func (s *FileSemantic) ReceiverType(h api.SymbolHandle) (api.TypeHandle, bool) {
	if h.Kind != api.HandleCallable {
		return 0, false
	}
	sig, ok := sema.CallableSymbol(h.ID).Data().Signature.Get()
	if !ok || sig.Receiver == 0 {
		return 0, false
	}
	return api.TypeHandle(sig.Receiver), true
}

func (s *FileSemantic) TypeParameters(h api.SymbolHandle) []api.SymbolHandle {
	var params []sema.TypeParamId
	switch h.Kind {
	case api.HandleCallable:
		params = sema.CallableSymbol(h.ID).Data().TypeParameters
	case api.HandleClass:
		params = sema.ClassSymbol(h.ID).Data().TypeParameters
	}
	out := make([]api.SymbolHandle, len(params))
	for i, p := range params {
		out[i] = api.TypeParameterHandle(uint32(p))
	}
	return out
}

func (s *FileSemantic) Annotations(h api.SymbolHandle) []api.AnnotationInfo {
	var as []sema.AnnotationValue
	var ok bool
	switch h.Kind {
	case api.HandleCallable:
		as, ok = sema.CallableSymbol(h.ID).Data().Annotations.Get()
	case api.HandleClass:
		as, ok = sema.ClassSymbol(h.ID).Data().Annotations.Get()
	default:
		as, ok = sema.TypeParamId(h.ID).Data().Annotations.Get()
	}
	if !ok {
		return nil
	}
	out := make([]api.AnnotationInfo, len(as))
	for i := range as {
		out[i] = s.convertAnnotation(&as[i])
	}
	return out
}

func (s *FileSemantic) Overridden(h api.SymbolHandle) []api.SymbolHandle {
	if h.Kind != api.HandleCallable {
		return nil
	}
	c := sema.CallableSymbol(h.ID)
	d := c.Data()
	if d.DispatchClass == 0 {
		return nil
	}
	class, ok := s.classSymbol(d.DispatchClass)
	if !ok || (d.Kind != sema.CallableFunction && d.Kind != sema.CallableProperty) {
		return nil
	}
	scope := s.phase.ScopeSession(s.session).UnsubstitutedScope(class)
	var out []api.SymbolHandle
	for _, x := range memberscope.GetDirectOverriddenSafe(scope, c) {
		unwrapped := []sema.CallableSymbol{memberscope.UnwrapSubstitutionOverrides(x)}
		if memberscope.IsIntersectionOverride(x) {
			unwrapped = x.Data().Intersections
		}
		for _, u := range unwrapped {
			h := api.CallableHandle(uint32(memberscope.UnwrapSubstitutionOverrides(u)))
			dup := false
			for _, o := range out {
				dup = dup || o == h
			}
			if !dup {
				out = append(out, h)
			}
		}
	}
	return out
}

func (s *FileSemantic) Supertypes(h api.SymbolHandle) []api.TypeHandle {
	if h.Kind != api.HandleClass {
		return nil
	}
	sup, ok := sema.ClassSymbol(h.ID).Data().Supertypes.Get()
	if !ok {
		return nil
	}
	out := make([]api.TypeHandle, len(sup))
	for i, t := range sup {
		out[i] = api.TypeHandle(t)
	}
	return out
}

func (s *FileSemantic) DeclarationNode(h api.SymbolHandle) (NodeID, bool) {
	switch h.Kind {
	case api.HandleCallable:
		return s.fileTreeNode(sema.CallableSymbol(h.ID).Data().Origin)
	case api.HandleClass:
		return s.fileTreeNode(sema.ClassSymbol(h.ID).Data().Origin)
	}
	return 0, false
}

func (s *FileSemantic) InspectDeclaration(h api.SymbolHandle, visitor func(t *Tree, node NodeID, sem api.Semantic)) bool {
	if n, ok := s.DeclarationNode(h); ok {
		visitor(s.tree, n, api.Semantic{B: s})
		return true
	}
	var o sema.Origin
	switch h.Kind {
	case api.HandleCallable:
		o = sema.CallableSymbol(h.ID).Data().Origin
	case api.HandleClass:
		o = sema.ClassSymbol(h.ID).Data().Origin
	default:
		return false
	}
	if o.Kind != sema.OriginSource && o.Kind != sema.OriginLocal {
		return false
	}
	if s.sourceTrees == nil {
		return false
	}
	tree := s.sourceTrees(o.File)
	if tree == nil {
		return false
	}
	other := s.otherFile(o.File, tree)
	n, ok := other.DeclarationNode(h)
	if !ok {
		return false
	}
	visitor(tree, n, api.Semantic{B: other})
	return true
}

func (s *FileSemantic) DeclaredMembers(h api.SymbolHandle) []api.SymbolHandle {
	if h.Kind != api.HandleClass {
		return nil
	}
	m, ok := sema.ClassSymbol(h.ID).Data().Members.Get()
	if !ok || m == nil {
		return nil
	}
	var out []api.SymbolHandle
	for _, c := range m.Constructors {
		out = append(out, api.CallableHandle(uint32(c)))
	}
	var callables []sema.CallableSymbol
	for _, v := range m.Callables {
		callables = append(callables, v...)
	}
	for _, v := range m.StaticCallables {
		callables = append(callables, v...)
	}
	sort.Slice(callables, func(i, j int) bool { return callables[i] < callables[j] })
	for _, c := range callables {
		out = append(out, api.CallableHandle(uint32(c)))
	}
	nested := make([]sema.ClassId, 0, len(m.Classifiers))
	for _, c := range m.Classifiers {
		nested = append(nested, c)
	}
	sort.SliceStable(nested, func(i, j int) bool { return nested[i].String() < nested[j].String() })
	for _, id := range nested {
		if c, ok := s.classSymbol(id); ok {
			out = append(out, api.ClassHandle(uint32(c)))
		}
	}
	return out
}

func (s *FileSemantic) MemberScopeCallables(h api.SymbolHandle) []api.SymbolHandle {
	if h.Kind != api.HandleClass {
		return nil
	}
	scope := s.phase.ScopeSession(s.session).UnsubstitutedScope(sema.ClassSymbol(h.ID))
	names := make([]sema.Name, 0, len(scope.CallableNames()))
	for n := range scope.CallableNames() {
		names = append(names, n)
	}
	sort.Slice(names, func(i, j int) bool { return names[i].String() < names[j].String() })
	var out []api.SymbolHandle
	for _, n := range names {
		scope.ProcessFunctionsByName(n, func(f sema.CallableSymbol) { out = append(out, api.CallableHandle(uint32(f))) })
		scope.ProcessPropertiesByName(n, func(p sema.CallableSymbol) { out = append(out, api.CallableHandle(uint32(p))) })
	}
	return out
}

// otherFile is the semantic model of another source file (declarations visited through
// InspectDeclaration), indexed once per file for this model and the ones it leads to.
func (s *FileSemantic) otherFile(file sema.FileId, tree *Tree) *FileSemantic {
	if file == s.file {
		return s
	}
	if s.others == nil {
		s.others = map[sema.FileId]*FileSemantic{s.file: s}
	}
	if o, ok := s.others[file]; ok {
		return o
	}
	// The other file's bodies are read whole (New): all of them resolved first.
	s.phase.AwaitFile(file)
	o := New(s.phase, file, tree, nil)
	o.sourceTrees = s.sourceTrees
	o.others = s.others
	s.others[file] = o
	return o
}

func (s *FileSemantic) EnumEntries(h api.SymbolHandle) []api.SymbolHandle {
	if h.Kind != api.HandleClass {
		return nil
	}
	m, ok := sema.ClassSymbol(h.ID).Data().Members.Get()
	if !ok || m == nil {
		return nil
	}
	out := make([]api.SymbolHandle, len(m.EnumEntries))
	for i, e := range m.EnumEntries {
		out[i] = api.CallableHandle(uint32(e))
	}
	return out
}

func (s *FileSemantic) SealedInheritors(h api.SymbolHandle) []api.SymbolHandle {
	if h.Kind != api.HandleClass {
		return nil
	}
	ids, _ := sema.ClassSymbol(h.ID).Data().SealedInheritors.Get()
	var out []api.SymbolHandle
	for _, id := range ids {
		if c, ok := s.classSymbol(id); ok {
			out = append(out, api.ClassHandle(uint32(c)))
		}
	}
	return out
}
