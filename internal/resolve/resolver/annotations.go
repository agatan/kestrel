package resolver

// Port of phases/annotations.rs: the annotations of non-local declarations (after TYPES,
// before STATUS) with the constant evaluator (FirExpressionEvaluator subset) over raw HIR,
// const val values (CONSTANT_EVALUATION) and the early @Deprecated of
// COMPILER_REQUIRED_ANNOTATIONS.

import (
	"math"
	"slices"
	"strconv"
	"strings"
	"unicode/utf16"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/sema"
)

// ResolveAnnotationsOfFile runs the phase for one file.
func ResolveAnnotationsOfFile(r *Resolver, session sema.SessionId, fileIdx uint32) {
	file := r.Session(session).File(fileIdx)
	w := &annotationWalker{e: newEvaluator(r, session, fileIdx, nil)}
	for _, d := range file.Declarations {
		w.declaration(file, d)
	}
}

type annotationWalker struct{ e *evaluator }

func (w *annotationWalker) symbol(d sema.DeclId) DeclSymbol {
	return w.e.r.Session(w.e.session).Sources.FileSymbols[w.e.fileIdx].Get(d)
}

func (w *annotationWalker) values(file *hir.File, annotations []sema.ExprId, accept func(hir.AnnotationUseSiteTarget) bool) []sema.AnnotationValue {
	var out []sema.AnnotationValue
	for _, a := range annotations {
		call, ok := file.Arena.Expr(a).Kind.(*hir.AnnotationCall)
		if !ok || !accept(call.UseSiteTarget) {
			continue
		}
		if v, ok := w.e.annotation(file, a); ok {
			out = append(out, v)
		}
	}
	return out
}

func acceptAll(hir.AnnotationUseSiteTarget) bool { return true }

func (w *annotationWalker) typeParameters(file *hir.File, params []sema.DeclId) {
	for _, p := range params {
		v := w.values(file, file.Arena.Decl(p).Annotations, acceptAll)
		if s := w.symbol(p); s.Kind == DeclTypeParameter {
			s.Param.Data().Annotations.Set(v)
		}
	}
}

func (w *annotationWalker) callable(file *hir.File, d sema.DeclId, accept func(hir.AnnotationUseSiteTarget) bool) (sema.CallableSymbol, bool) {
	v := w.values(file, file.Arena.Decl(d).Annotations, accept)
	s := w.symbol(d)
	if s.Kind != DeclCallable {
		return 0, false
	}
	s.Callable.Data().Annotations.Set(v)
	return s.Callable, true
}

func (w *annotationWalker) declaration(file *hir.File, d sema.DeclId) {
	decl := file.Arena.Decl(d)
	switch k := decl.Kind.(type) {
	case *hir.ClassDecl:
		v := w.values(file, decl.Annotations, acceptAll)
		s := w.symbol(d)
		if s.Kind != DeclClass {
			panic("resolver: a class declaration without a class symbol")
		}
		s.Class.Data().Annotations.Set(v)
		w.typeParameters(file, k.TypeParameters)
		w.e.classes = append(w.e.classes, s.Class)
		for _, m := range k.Declarations {
			w.declaration(file, m)
		}
		w.e.classes = w.e.classes[:len(w.e.classes)-1]
	case *hir.TypeAliasDecl:
		v := w.values(file, decl.Annotations, acceptAll)
		if s := w.symbol(d); s.Kind == DeclClass {
			s.Class.Data().Annotations.Set(v)
		}
		w.typeParameters(file, k.TypeParameters)
	case *hir.FunctionDecl:
		w.callable(file, d, acceptAll)
		w.typeParameters(file, k.TypeParameters)
	case *hir.ConstructorDecl, *hir.EnumEntryDecl:
		w.callable(file, d, acceptAll)
	case *hir.PropertyDecl:
		sym, ok := w.callable(file, d, func(t hir.AnnotationUseSiteTarget) bool {
			switch t {
			case hir.TargetPropertyGetter, hir.TargetPropertySetter, hir.TargetField, hir.TargetPropertyDelegateField, hir.TargetSetterParameter:
				return false
			}
			return true
		})
		w.typeParameters(file, k.TypeParameters)
		for _, x := range [...]struct {
			accessor sema.DeclId
			target   hir.AnnotationUseSiteTarget
		}{{k.Getter, hir.TargetPropertyGetter}, {k.Setter, hir.TargetPropertySetter}} {
			if x.accessor == 0 {
				continue
			}
			v := w.values(file, file.Arena.Decl(x.accessor).Annotations, acceptAll)
			v = append(v, w.values(file, decl.Annotations, func(t hir.AnnotationUseSiteTarget) bool { return t == x.target })...)
			if s := w.symbol(x.accessor); s.Kind == DeclCallable {
				s.Callable.Data().Annotations.Set(v)
			}
		}
		// The backing field: the raw builder put the property's @field: / @delegate: annotations
		// on it.
		if k.BackingField != 0 {
			if s := w.symbol(k.BackingField); s.Kind == DeclCallable {
				s.Callable.Data().Annotations.Set(w.values(file, file.Arena.Decl(k.BackingField).Annotations, acceptAll))
			}
		}
		if ok && decl.Modifiers.Has(hir.ModConst) {
			ConstValueOf(w.e.r, sym)
		}
	}
}

// evaluating are the const vals being evaluated (recursion guard).
var evaluating progressSet[sema.CallableSymbol]

// ConstValueOf is the value of a const val (or Java constant): CallableData.Constant,
// evaluating the initializer of a source const val on demand (CONSTANT_EVALUATION).
func ConstValueOf(r *Resolver, s sema.CallableSymbol) (sema.ConstValue, bool) {
	d := s.Data()
	if c, ok := d.Constant.Get(); ok {
		if c == nil {
			return sema.ConstValue{}, false
		}
		return *c, true
	}
	if d.Origin.Kind != sema.OriginSource || s.Kind() != sema.CallableProperty {
		return sema.ConstValue{}, false
	}
	session, fileIdx := r.FileLoc(d.Origin.File)
	file := r.HirFile(d.Origin.File)
	decl := file.Arena.Decl(d.Origin.Decl)
	if !decl.Modifiers.Has(hir.ModConst) {
		return sema.ConstValue{}, false
	}
	p, ok := decl.Kind.(*hir.PropertyDecl)
	if !ok || p.Initializer == nil {
		return sema.ConstValue{}, false
	}
	var v sema.ConstValue
	var found bool
	if !evaluating.guarded(s, func() {
		e := newEvaluator(r, session, fileIdx, headerContainingClasses(r, session, fileIdx, d.Origin.Decl))
		expected, _ := d.ReturnType.Get()
		v, found = e.eval(file.Body(p.Initializer.Body), p.Initializer.Root, expected)
	}) {
		return sema.ConstValue{}, false
	}
	if found {
		d.Constant.Set(&v)
	} else {
		d.Constant.Set(nil)
	}
	return v, found
}

// targetKind is what a name refers to in an annotation argument.
type target struct {
	callable sema.CallableSymbol
	class    sema.ClassSymbol
	pkg      sema.FqName
}

// evaluator is the constant evaluator (FirExpressionEvaluator subset) over raw HIR.
type evaluator struct {
	r       *Resolver
	session sema.SessionId
	fileIdx uint32
	// classes are the containing classes, outermost first.
	classes []sema.ClassSymbol
	scopes  *FileScopes
}

func newEvaluator(r *Resolver, session sema.SessionId, fileIdx uint32, classes []sema.ClassSymbol) *evaluator {
	return &evaluator{r: r, session: session, fileIdx: fileIdx, classes: classes, scopes: FileScopesOf(r, session, fileIdx)}
}

func (e *evaluator) class(id sema.ClassId) (sema.ClassSymbol, bool) {
	return e.r.ClassLike(e.session, id)
}

// annotation is an annotation call of the file arena.
func (e *evaluator) annotation(file *hir.File, a sema.ExprId) (sema.AnnotationValue, bool) {
	m, ok := e.r.Session(e.session).annotationClasses[e.fileIdx].Get()
	if !ok {
		return sema.AnnotationValue{}, false
	}
	classId, ok := m[a]
	if !ok {
		return sema.AnnotationValue{}, false
	}
	return e.annotationOf(file, a, classId)
}

type evalArgument struct {
	name   sema.Name
	spread bool
	expr   sema.ExprId
}

func evalArguments(arguments []hir.Argument) []evalArgument {
	out := make([]evalArgument, len(arguments))
	for i, x := range arguments {
		switch x.Kind {
		case hir.ArgNamed:
			out[i] = evalArgument{x.Name, false, x.Expr}
		case hir.ArgNamedSpread:
			out[i] = evalArgument{x.Name, true, x.Expr}
		case hir.ArgSpread:
			out[i] = evalArgument{0, true, x.Expr}
		default:
			out[i] = evalArgument{0, false, x.Expr}
		}
	}
	return out
}

func (e *evaluator) annotationOf(file *hir.File, a sema.ExprId, classId sema.ClassId) (sema.AnnotationValue, bool) {
	call, ok := file.Arena.Expr(a).Kind.(*hir.AnnotationCall)
	if !ok {
		return sema.AnnotationValue{}, false
	}
	return e.annotationValue(classId, file.Body(call.ArgumentsBody), evalArguments(call.Arguments)), true
}

type annotationParam struct {
	name    sema.Name
	typ     sema.TypeId
	element sema.TypeId
}

// annotationValue maps arguments to the primary constructor parameters of the annotation class.
func (e *evaluator) annotationValue(classId sema.ClassId, body *hir.Body, args []evalArgument) sema.AnnotationValue {
	var params []annotationParam
	if c, ok := e.class(classId); ok {
		if m, ok := firjava.ClassMembers(c); ok && len(m.Constructors) > 0 {
			if sig, ok := m.Constructors[0].Data().Signature.Get(); ok && sig != nil {
				for _, p := range sig.ValueParameters {
					params = append(params, annotationParam{p.Name, p.Type, p.VarargElement})
				}
			}
		}
	}
	var arguments []sema.AnnotationArgument
	var varargName sema.Name
	var varargValues []sema.ConstValue
	hasVararg := false
	position := 0
	for _, a := range args {
		var param annotationParam
		found := false
		if a.name != 0 {
			for _, p := range params {
				if p.name == a.name {
					param, found = p, true
					break
				}
			}
		} else if position < len(params) {
			param, found = params[position], true
			if param.element == 0 {
				position++
			}
		}
		if !found {
			continue
		}
		switch {
		case param.element != 0 && a.name == 0 && !a.spread:
			if v, ok := e.eval(body, a.expr, param.element); ok {
				if !hasVararg {
					varargName, hasVararg = param.name, true
				}
				varargValues = append(varargValues, v)
			}
		case param.element != 0 && a.name == 0 && a.spread:
			if v, ok := e.eval(body, a.expr, param.typ); ok && v.Kind == sema.ConstArray {
				if !hasVararg {
					varargName, hasVararg = param.name, true
				}
				varargValues = append(varargValues, v.Array...)
			}
		case param.element != 0 && a.name != 0 && !a.spread:
			if v, ok := e.eval(body, a.expr, param.element); ok {
				if v.Kind == sema.ConstArray {
					arguments = append(arguments, sema.AnnotationArgument{Name: param.name, Value: v})
				} else {
					arguments = append(arguments, sema.AnnotationArgument{Name: param.name, Value: sema.ConstValue{Kind: sema.ConstArray, Array: []sema.ConstValue{v}}})
				}
			}
		default:
			if v, ok := e.eval(body, a.expr, param.typ); ok {
				arguments = append(arguments, sema.AnnotationArgument{Name: param.name, Value: v})
			}
		}
	}
	if hasVararg {
		arguments = append(arguments, sema.AnnotationArgument{Name: varargName, Value: sema.ConstValue{Kind: sema.ConstArray, Array: varargValues}})
	}
	return sema.AnnotationValue{ClassId: classId, Arguments: arguments}
}

func (e *evaluator) classMember(c sema.ClassSymbol, name sema.Name) (target, bool) {
	members, ok := firjava.ClassMembers(c)
	if !ok {
		return target{}, false
	}
	for _, x := range members.EnumEntries {
		if x.Name() == name {
			return target{callable: x}, true
		}
	}
	for _, x := range members.Callables[name] {
		if k := x.Kind(); k == sema.CallableProperty || k == sema.CallableField || k == sema.CallableEnumEntry {
			return target{callable: x}, true
		}
	}
	for _, x := range members.StaticCallables[name] {
		if k := x.Kind(); k == sema.CallableProperty || k == sema.CallableField {
			return target{callable: x}, true
		}
	}
	if n, ok := NestedClassifier(e.r, e.session, c, name); ok {
		return target{class: n}, true
	}
	if c.Data().Companion == 0 {
		return target{}, false
	}
	companion, ok := NestedClassifier(e.r, e.session, c, c.Data().Companion)
	if !ok {
		return target{}, false
	}
	cm, ok := companion.Data().Members.Get()
	if !ok {
		return target{}, false
	}
	for _, x := range cm.Callables[name] {
		if x.Kind() == sema.CallableProperty {
			return target{callable: x}, true
		}
	}
	return target{}, false
}

func (e *evaluator) resolveName(name sema.Name) (target, bool) {
	for i := len(e.classes) - 1; i >= 0; i-- {
		if t, ok := e.classMember(e.classes[i], name); ok {
			return t, true
		}
	}
	for i := range e.scopes.Scopes {
		scope := &e.scopes.Scopes[i]
		var found target
		has := false
		scope.ProcessCallablesByName(e.r, e.session, nil, name, func(c sema.CallableSymbol, _ sema.ClassSymbol) {
			if k := c.Kind(); !has && (k == sema.CallableProperty || k == sema.CallableField || k == sema.CallableEnumEntry) {
				found, has = target{callable: c}, true
			}
		})
		if !has {
			scope.ProcessClassifiersByNameWithSubstitution(e.r, e.session, name, func(c ScopeClassifier, _ ScopeSubstitution) {
				if !has && c.Class != 0 {
					found, has = target{class: c.Class}, true
				}
			})
		}
		if has {
			return found, true
		}
	}
	pkg := sema.FqRoot.Child(name)
	if e.r.HasPackage(e.session, pkg) {
		return target{pkg: pkg}, true
	}
	return target{}, false
}

func (e *evaluator) resolveQualified(receiver target, name sema.Name) (target, bool) {
	switch {
	case receiver.class != 0:
		c := receiver.class
		if c.Data().Like.Tag == sema.LikeTypeAlias {
			if x, ok := e.r.AliasExpansion(c); ok && x.Kind() == sema.KClass {
				if ec, ok := e.class(x.ClassId()); ok {
					c = ec
				}
			}
		}
		return e.classMember(c, name)
	case receiver.pkg != 0:
		if c, ok := e.class(sema.TopLevelClassId(receiver.pkg, name)); ok {
			return target{class: c}, true
		}
		for _, c := range e.r.TopLevelCallables(nil, e.session, receiver.pkg, name) {
			if c.Kind() == sema.CallableProperty {
				return target{callable: c}, true
			}
		}
		child := receiver.pkg.Child(name)
		if e.r.HasPackage(e.session, child) {
			return target{pkg: child}, true
		}
	}
	return target{}, false
}

var kotlinPackageFq = sema.ParseFqName("kotlin")

// resolvesToStdlibExtension: the first scope declaring a callable name is a default import of
// kotlin: the compile-time extensions (mod, floorDiv, code) are constant only as stdlib calls
// (fromKotlinPackage), not when a declaration of the file or an import shadows them.
func (e *evaluator) resolvesToStdlibExtension(name sema.Name) bool {
	for i := range e.scopes.Scopes {
		var fromKotlin, has bool
		e.scopes.Scopes[i].ProcessCallablesByName(e.r, e.session, nil, name, func(c sema.CallableSymbol, _ sema.ClassSymbol) {
			if !has {
				fromKotlin, has = c.Data().Id.Package == kotlinPackageFq, true
			}
		})
		if has {
			return fromKotlin
		}
	}
	return false
}

func (e *evaluator) targetOf(body *hir.Body, x sema.ExprId) (target, bool) {
	q, ok := body.Expr(x).Kind.(*hir.QualifiedAccess)
	if !ok {
		return target{}, false
	}
	switch {
	case q.Callee.Kind == hir.RefNamed:
		if q.ExplicitReceiver == 0 {
			return e.resolveName(q.Callee.Name)
		}
		rt, ok := e.targetOf(body, q.ExplicitReceiver)
		if !ok {
			return target{}, false
		}
		return e.resolveQualified(rt, q.Callee.Name)
	case q.Callee.Kind == hir.RefResolvedNamed && q.Callee.ResolvedSymbol.Kind == hir.SymCallable && q.Callee.ResolvedSymbol.Callable != 0:
		return target{callable: q.Callee.ResolvedSymbol.Callable}, true
	}
	return target{}, false
}

func constInt(v int64) sema.ConstValue {
	return sema.ConstValue{Kind: sema.ConstInt, I: int64(int32(v))}
}
func constBool(b bool) sema.ConstValue {
	v := sema.ConstValue{Kind: sema.ConstBool}
	if b {
		v.I = 1
	}
	return v
}

func (e *evaluator) eval(body *hir.Body, x sema.ExprId, expected sema.TypeId) (sema.ConstValue, bool) {
	var expectedClass sema.ClassId
	if expected != 0 {
		if l := expected.LowerBoundIfFlexible(); l.Kind() == sema.KClass {
			expectedClass = l.ClassId()
		}
	}
	none := sema.ConstValue{}
	switch k := body.Expr(x).Kind.(type) {
	case *hir.Literal:
		return literalValue(k.Kind, &k.Value, expectedClass)
	case *hir.StringConcatenation:
		var b strings.Builder
		for _, a := range k.Arguments {
			v, ok := e.eval(body, a, 0)
			if !ok {
				return none, false
			}
			s, ok := constToString(v)
			if !ok {
				return none, false
			}
			b.WriteString(s)
		}
		return sema.ConstValue{Kind: sema.ConstString, S: b.String()}, true
	case *hir.QualifiedAccess:
		t, ok := e.targetOf(body, x)
		if ok {
			if t.callable == 0 {
				return none, false
			}
			if t.callable.Kind() == sema.CallableEnumEntry {
				cls := t.callable.Data().Id.Class
				if cls == 0 {
					return none, false
				}
				return sema.ConstValue{Kind: sema.ConstEnum, Class: cls, Name: t.callable.Name()}, true
			}
			v, ok := ConstValueOf(e.r, t.callable)
			if !ok {
				return none, false
			}
			return convertConst(v, expectedClass), true
		}
		if k.Callee.Kind != hir.RefNamed || k.ExplicitReceiver == 0 {
			return none, false
		}
		rv, ok := e.eval(body, k.ExplicitReceiver, 0)
		if !ok {
			return none, false
		}
		switch {
		case k.Callee.Name.String() == "length" && rv.Kind == sema.ConstString:
			return constInt(int64(len(utf16.Encode([]rune(rv.S))))), true
		case k.Callee.Name.String() == "code" && rv.Kind == sema.ConstChar && e.resolvesToStdlibExtension(k.Callee.Name):
			return constInt(rv.I), true
		}
		return none, false
	case *hir.Comparison:
		v, ok := e.eval(body, k.CompareToCall, 0)
		if !ok || v.Kind != sema.ConstInt {
			return none, false
		}
		sign := v.I
		switch k.Op {
		case hir.OpLt:
			return constBool(sign < 0), true
		case hir.OpLtEq:
			return constBool(sign <= 0), true
		case hir.OpGt:
			return constBool(sign > 0), true
		}
		return constBool(sign >= 0), true
	case *hir.Equality:
		if k.Op == hir.OpIdentity || k.Op == hir.OpNotIdentity {
			return none, false
		}
		a, ok1 := e.eval(body, k.Left, 0)
		if !ok1 {
			return none, false
		}
		b, ok2 := e.eval(body, k.Right, 0)
		if !ok2 {
			return none, false
		}
		equal, ok := constEquals(a, b)
		if !ok {
			return none, false
		}
		return constBool(equal == (k.Op == hir.OpEq)), true
	case *hir.BooleanOperator:
		a, ok1 := e.eval(body, k.Left, 0)
		b, ok2 := e.eval(body, k.Right, 0)
		if !ok1 || !ok2 || a.Kind != sema.ConstBool || b.Kind != sema.ConstBool {
			return none, false
		}
		if k.IsAnd {
			return constBool(a.I != 0 && b.I != 0), true
		}
		return constBool(a.I != 0 || b.I != 0), true
	case *hir.GetClass:
		t, ok := e.targetOf(body, k.Argument)
		if !ok || t.class == 0 {
			return none, false
		}
		args := make([]sema.Projection, len(t.class.Data().TypeParameters))
		for i := range args {
			args[i] = sema.StarProjection
		}
		return sema.ConstValue{Kind: sema.ConstClass, Type: sema.ClassType(t.class.ClassId(), args, false)}, true
	case *hir.CollectionLiteral:
		element := arrayElementType(expected)
		out := make([]sema.ConstValue, 0, len(k.Elements))
		for _, el := range k.Elements {
			v, ok := e.eval(body, el, element)
			if !ok {
				return none, false
			}
			out = append(out, v)
		}
		return sema.ConstValue{Kind: sema.ConstArray, Array: out}, true
	case *hir.Call:
		if k.Callee.Kind != hir.RefNamed {
			return none, false
		}
		name := k.Callee.Name
		n := name.String()
		switch {
		case k.ExplicitReceiver == 0 && isArrayOfName(n):
			element := arrayElementType(expected)
			var out []sema.ConstValue
			for _, a := range k.Arguments {
				exp := element
				if a.Kind == hir.ArgSpread {
					exp = expected
				}
				v, ok := e.eval(body, a.Expr, exp)
				if !ok {
					return none, false
				}
				if a.Kind == hir.ArgSpread && v.Kind == sema.ConstArray {
					out = append(out, v.Array...)
				} else {
					out = append(out, v)
				}
			}
			return sema.ConstValue{Kind: sema.ConstArray, Array: out}, true
		case k.ExplicitReceiver != 0 && (n == "mod" || n == "floorDiv") && !e.resolvesToStdlibExtension(name):
			return none, false
		case k.ExplicitReceiver != 0 && len(k.Arguments) <= 1:
			if lhs, ok := e.eval(body, k.ExplicitReceiver, 0); ok {
				var rhs *sema.ConstValue
				if len(k.Arguments) > 0 {
					v, ok := e.eval(body, k.Arguments[0].Expr, 0)
					if !ok {
						return none, false
					}
					rhs = &v
				}
				v, ok := evaluateOperator(n, lhs, rhs)
				if !ok {
					return none, false
				}
				return convertConst(v, expectedClass), true
			}
			rt, ok := e.targetOf(body, k.ExplicitReceiver)
			if !ok {
				return none, false
			}
			t, ok := e.resolveQualified(rt, name)
			if !ok {
				return none, false
			}
			return e.nestedAnnotation(body, t, k.Arguments)
		case k.ExplicitReceiver == 0:
			t, ok := e.resolveName(name)
			if !ok {
				return none, false
			}
			return e.nestedAnnotation(body, t, k.Arguments)
		}
		return none, false
	case *hir.Block:
		if len(k.Statements) == 1 && !k.Statements[0].IsDecl {
			return e.eval(body, k.Statements[0].Expr, expected)
		}
	}
	return none, false
}

func isArrayOfName(n string) bool {
	switch n {
	case "arrayOf", "emptyArray", "intArrayOf", "longArrayOf", "shortArrayOf", "byteArrayOf", "charArrayOf", "booleanArrayOf", "floatArrayOf", "doubleArrayOf":
		return true
	}
	return false
}

func (e *evaluator) nestedAnnotation(body *hir.Body, t target, arguments []hir.Argument) (sema.ConstValue, bool) {
	if t.class == 0 {
		return sema.ConstValue{}, false
	}
	if l := t.class.Data().Like; l.Tag != sema.LikeClass || l.Class != sema.KindAnnotationClass {
		return sema.ConstValue{}, false
	}
	a := e.annotationValue(t.class.ClassId(), body, evalArguments(arguments))
	return sema.ConstValue{Kind: sema.ConstAnnotation, Annotation: &a}, true
}

func arrayElementType(t sema.TypeId) sema.TypeId {
	if t == 0 {
		return 0
	}
	l := t.LowerBoundIfFlexible()
	if l.Kind() != sema.KClass {
		return 0
	}
	ids := sema.StandardClassIDs()
	class := l.ClassId()
	if class == ids.Array {
		if args := t.TypeArguments(); len(args) > 0 && !args[0].IsStar() {
			return args[0].Type
		}
		return 0
	}
	var primitive sema.ClassId
	switch class.ShortName().String() {
	case "IntArray":
		primitive = ids.Int
	case "LongArray":
		primitive = ids.Long
	case "ShortArray":
		primitive = ids.Short
	case "ByteArray":
		primitive = ids.Byte
	case "CharArray":
		primitive = ids.Char
	case "BooleanArray":
		primitive = ids.Boolean
	case "FloatArray":
		primitive = ids.Float
	case "DoubleArray":
		primitive = ids.Double
	default:
		return 0
	}
	return sema.ClassType(primitive, nil, false)
}

func constOf(k sema.ConstKind, i int64) sema.ConstValue { return sema.ConstValue{Kind: k, I: i} }
func constFloat(f float32) sema.ConstValue {
	return sema.ConstValue{Kind: sema.ConstFloat, F: float64(f)}
}
func constDouble(f float64) sema.ConstValue { return sema.ConstValue{Kind: sema.ConstDouble, F: f} }

// literalValue is the constant of a literal.
func literalValue(kind hir.LiteralKind, v *hir.LiteralValue, expected sema.ClassId) (sema.ConstValue, bool) {
	ids := sema.StandardClassIDs()
	switch {
	case kind == hir.LitNull:
		return sema.ConstValue{Kind: sema.ConstNull}, true
	case kind == hir.LitBoolean && v.Kind == hir.ValBool:
		return constBool(v.I != 0), true
	case kind == hir.LitChar && v.Kind == hir.ValChar:
		return constOf(sema.ConstChar, int64(uint16(v.I))), true
	case kind == hir.LitString && v.Kind == hir.ValString:
		return sema.ConstValue{Kind: sema.ConstString, S: v.S}, true
	case kind == hir.LitFloat && v.Kind == hir.ValFloat:
		return constFloat(float32(v.F)), true
	case kind == hir.LitDouble && v.Kind == hir.ValDouble:
		if expected == ids.Float {
			return constFloat(float32(v.F)), true
		}
		return constDouble(v.F), true
	}
	if v.Kind != hir.ValInteger {
		return sema.ConstValue{}, false
	}
	i := v.I
	switch kind {
	case hir.LitLong:
		return constOf(sema.ConstLong, i), true
	case hir.LitByte:
		return constOf(sema.ConstByte, int64(int8(i))), true
	case hir.LitShort:
		return constOf(sema.ConstShort, int64(int16(i))), true
	case hir.LitInt:
		return constInt(i), true
	case hir.LitIntegerLiteral:
		if i >= math.MinInt32 && i <= math.MaxInt32 {
			return convertConst(constInt(i), expected), true
		}
		return convertConst(constOf(sema.ConstLong, i), expected), true
	case hir.LitUnsignedInt, hir.LitUnsignedIntegerLiteral:
		switch {
		case expected == ids.ULong:
			return constOf(sema.ConstULong, i), true
		case expected == ids.UShort:
			return constOf(sema.ConstUShort, int64(uint16(i))), true
		case expected == ids.UByte:
			return constOf(sema.ConstUByte, int64(uint8(i))), true
		case i >= 0 && i <= math.MaxUint32:
			return constOf(sema.ConstUInt, int64(uint32(i))), true
		}
		return constOf(sema.ConstULong, i), true
	case hir.LitUnsignedLong:
		return constOf(sema.ConstULong, i), true
	case hir.LitUnsignedByte:
		return constOf(sema.ConstUByte, int64(uint8(i))), true
	case hir.LitUnsignedShort:
		return constOf(sema.ConstUShort, int64(uint16(i))), true
	}
	return sema.ConstValue{}, false
}

// convertConst is the integer conversion to the expected type (integer literal approximation).
func convertConst(v sema.ConstValue, expected sema.ClassId) sema.ConstValue {
	ids := sema.StandardClassIDs()
	if expected == 0 {
		return v
	}
	var n int64
	switch {
	case v.Kind == sema.ConstInt:
		n = v.I
	case v.Kind == sema.ConstLong && expected != ids.Long:
		n = v.I
	default:
		return v
	}
	switch expected {
	case ids.Long:
		return constOf(sema.ConstLong, n)
	case ids.Short:
		return constOf(sema.ConstShort, int64(int16(n)))
	case ids.Byte:
		return constOf(sema.ConstByte, int64(int8(n)))
	case ids.Double:
		return constDouble(float64(n))
	case ids.Float:
		return constFloat(float32(n))
	}
	return v
}

// constToString is the string form of a constant in templates and toString.
func constToString(v sema.ConstValue) (string, bool) {
	switch v.Kind {
	case sema.ConstString:
		return v.S, true
	case sema.ConstInt, sema.ConstLong, sema.ConstShort, sema.ConstByte:
		return strconv.FormatInt(v.I, 10), true
	case sema.ConstBool:
		return strconv.FormatBool(v.I != 0), true
	case sema.ConstChar:
		r := rune(uint16(v.I))
		if utf16.IsSurrogate(r) {
			return "", false
		}
		return string(r), true
	case sema.ConstDouble:
		return formatDouble(v.F), true
	case sema.ConstFloat:
		return formatDouble(float64(float32(v.F))), true
	case sema.ConstUInt:
		return strconv.FormatUint(uint64(uint32(v.I)), 10), true
	case sema.ConstULong:
		return strconv.FormatUint(uint64(v.I), 10), true
	case sema.ConstNull:
		return "null", true
	}
	return "", false
}

// formatDouble is Rust's f64 Display (with ".0" for integral finite values), as the Rust port.
func formatDouble(d float64) string {
	if d == math.Trunc(d) && !math.IsInf(d, 0) && !math.IsNaN(d) {
		return strconv.FormatFloat(d, 'f', 1, 64)
	}
	switch {
	case math.IsNaN(d):
		return "NaN"
	case math.IsInf(d, 1):
		return "inf"
	case math.IsInf(d, -1):
		return "-inf"
	}
	return strconv.FormatFloat(d, 'f', -1, 64)
}

// constEquals is FirExpressionEvaluator.visitEqualityOperatorCall (== / !=): operands of the
// constant types; values compare as boxed values do (Double.equals).
func constEquals(a, b sema.ConstValue) (bool, bool) {
	switch {
	case a.Kind == sema.ConstDouble && b.Kind == sema.ConstDouble:
		return (math.IsNaN(a.F) && math.IsNaN(b.F)) || math.Float64bits(a.F) == math.Float64bits(b.F), true
	case a.Kind == sema.ConstFloat && b.Kind == sema.ConstFloat:
		x, y := float32(a.F), float32(b.F)
		return (x != x && y != y) || math.Float32bits(x) == math.Float32bits(y), true
	}
	switch a.Kind {
	case sema.ConstBool, sema.ConstChar, sema.ConstByte, sema.ConstShort, sema.ConstInt, sema.ConstLong, sema.ConstString:
		return a.Kind == b.Kind && a.I == b.I && a.S == b.S, true
	}
	return false, false
}

// num is a primitive number as evaluated by evaluateBinary: integers widen to Int or Long,
// floating-point values to Float or Double (rank 0..3).
type num struct {
	rank uint8
	i    int64
	f    float64
}

func numOf(v sema.ConstValue) (num, bool) {
	switch v.Kind {
	case sema.ConstByte, sema.ConstShort, sema.ConstInt:
		return num{0, v.I, 0}, true
	case sema.ConstLong:
		return num{1, v.I, 0}, true
	case sema.ConstFloat:
		return num{2, 0, float64(float32(v.F))}, true
	case sema.ConstDouble:
		return num{3, 0, v.F}, true
	}
	return num{}, false
}

func (n num) asI64() int64 {
	if n.rank >= 2 {
		return saturatingI64(n.f)
	}
	return n.i
}

func (n num) asF64() float64 {
	if n.rank >= 2 {
		return n.f
	}
	return float64(n.i)
}

// saturatingI64 is Rust's `f as i64` (saturating, NaN -> 0).
func saturatingI64(f float64) int64 {
	switch {
	case f != f:
		return 0
	case f >= math.MaxInt64:
		return math.MaxInt64
	case f <= math.MinInt64:
		return math.MinInt64
	}
	return int64(f)
}

// saturatingI32 is Rust's `f as i32`.
func saturatingI32(f float64) int32 {
	switch {
	case f != f:
		return 0
	case f >= math.MaxInt32:
		return math.MaxInt32
	case f <= math.MinInt32:
		return math.MinInt32
	}
	return int32(f)
}

func signOf(c int) int64 {
	switch {
	case c < 0:
		return -1
	case c > 0:
		return 1
	}
	return 0
}

func compareUTF16(a, b string) int {
	x, y := utf16.Encode([]rune(a)), utf16.Encode([]rune(b))
	for i := 0; i < len(x) && i < len(y); i++ {
		if x[i] != y[i] {
			if x[i] < y[i] {
				return -1
			}
			return 1
		}
	}
	return len(x) - len(y)
}

// evaluateOperator is FirExpressionEvaluator for builtin calls on constants
// (isCompileTimeBuiltinCall without IntrinsicConstEvaluation): arithmetic, bitwise and unary
// operators, compareTo, floorDiv/mod, number conversions, toString, String.get and String.plus.
func evaluateOperator(name string, lhs sema.ConstValue, rhs *sema.ConstValue) (sema.ConstValue, bool) {
	none := sema.ConstValue{}
	if rhs == nil && name == "toString" {
		s, ok := constToString(lhs)
		return sema.ConstValue{Kind: sema.ConstString, S: s}, ok
	}
	if rhs != nil {
		b := *rhs
		switch {
		case name == "plus" && lhs.Kind == sema.ConstString:
			s, ok := constToString(b)
			if !ok {
				return none, false
			}
			return sema.ConstValue{Kind: sema.ConstString, S: lhs.S + s}, true
		case name == "get" && lhs.Kind == sema.ConstString && b.Kind == sema.ConstInt:
			u := utf16.Encode([]rune(lhs.S))
			if b.I < 0 || int(b.I) >= len(u) {
				return none, false
			}
			return constOf(sema.ConstChar, int64(u[b.I])), true
		case name == "compareTo" && lhs.Kind == sema.ConstString && b.Kind == sema.ConstString:
			return constInt(signOf(compareUTF16(lhs.S, b.S))), true
		case name == "compareTo" && lhs.Kind == sema.ConstChar && b.Kind == sema.ConstChar:
			return constInt(signOf(int(lhs.I - b.I))), true
		case name == "compareTo" && lhs.Kind == sema.ConstBool && b.Kind == sema.ConstBool:
			return constInt(signOf(int(lhs.I - b.I))), true
		case name == "plus" && lhs.Kind == sema.ConstChar && b.Kind == sema.ConstInt:
			return constOf(sema.ConstChar, int64(uint16(int32(lhs.I)+int32(b.I)))), true
		case name == "minus" && lhs.Kind == sema.ConstChar && b.Kind == sema.ConstInt:
			return constOf(sema.ConstChar, int64(uint16(int32(lhs.I)-int32(b.I)))), true
		case name == "minus" && lhs.Kind == sema.ConstChar && b.Kind == sema.ConstChar:
			return constInt(lhs.I - b.I), true
		case name == "and" && lhs.Kind == sema.ConstBool && b.Kind == sema.ConstBool:
			return constBool(lhs.I != 0 && b.I != 0), true
		case name == "or" && lhs.Kind == sema.ConstBool && b.Kind == sema.ConstBool:
			return constBool(lhs.I != 0 || b.I != 0), true
		case name == "xor" && lhs.Kind == sema.ConstBool && b.Kind == sema.ConstBool:
			return constBool((lhs.I != 0) != (b.I != 0)), true
		}
	} else if name == "not" && lhs.Kind == sema.ConstBool {
		return constBool(lhs.I == 0), true
	}
	if v, ok := numberConversion(name, lhs); ok {
		return v, true
	}
	a, ok := numOf(lhs)
	if !ok {
		return none, false
	}
	if rhs == nil {
		switch name {
		case "unaryPlus":
			if a.rank == 0 {
				return constInt(a.i), true
			}
			return lhs, true
		case "unaryMinus":
			switch a.rank {
			case 0:
				return constInt(int64(-int32(a.i))), true
			case 1:
				return constOf(sema.ConstLong, -a.i), true
			case 2:
				return constFloat(-float32(a.f)), true
			}
			return constDouble(-a.f), true
		case "inv":
			if a.rank == 0 && lhs.Kind == sema.ConstInt {
				return constInt(int64(^int32(a.i))), true
			}
			if a.rank == 1 {
				return constOf(sema.ConstLong, ^a.i), true
			}
		}
		return none, false
	}
	b, ok := numOf(*rhs)
	if !ok {
		return none, false
	}
	if name == "compareTo" {
		if a.rank >= 2 || b.rank >= 2 {
			x, y := a.asF64(), b.asF64()
			switch {
			case x < y:
				return constInt(-1), true
			case x > y:
				return constInt(1), true
			case x == y:
				return constInt(0), true
			}
			// partial_cmp is None: NaN orders last (is_nan().cmp(is_nan())).
			xn, yn := x != x, y != y
			switch {
			case xn == yn:
				return constInt(0), true
			case xn:
				return constInt(1), true
			}
			return constInt(-1), true
		}
		x, y := a.asI64(), b.asI64()
		switch {
		case x < y:
			return constInt(-1), true
		case x > y:
			return constInt(1), true
		}
		return constInt(0), true
	}
	switch name {
	case "shl", "shr", "ushr", "and", "or", "xor":
		isShift := name == "shl" || name == "shr" || name == "ushr"
		switch {
		case lhs.Kind == sema.ConstInt && rhs.Kind == sema.ConstInt:
			v, ok := intOp(name, lhs.I, rhs.I)
			return constInt(v), ok
		case lhs.Kind == sema.ConstLong && rhs.Kind == sema.ConstInt && isShift:
			v, ok := longOp(name, lhs.I, rhs.I)
			return constOf(sema.ConstLong, v), ok
		case lhs.Kind == sema.ConstLong && rhs.Kind == sema.ConstLong && !isShift:
			v, ok := longOp(name, lhs.I, rhs.I)
			return constOf(sema.ConstLong, v), ok
		}
		return none, false
	}
	switch max(a.rank, b.rank) {
	case 0:
		v, ok := intOp(name, a.asI64(), b.asI64())
		return constInt(v), ok
	case 1:
		v, ok := longOp(name, a.asI64(), b.asI64())
		return constOf(sema.ConstLong, v), ok
	case 2:
		v, ok := floatOp(name, float32(a.asF64()), float32(b.asF64()))
		return constFloat(v), ok
	}
	v, ok := doubleOp(name, a.asF64(), b.asF64())
	return constDouble(v), ok
}

// numberConversion is OperatorNameConventions.NUMBER_CONVERSIONS of numbers and Char.
func numberConversion(name string, v sema.ConstValue) (sema.ConstValue, bool) {
	var n num
	if v.Kind == sema.ConstChar {
		n = num{0, v.I, 0}
	} else {
		var ok bool
		if n, ok = numOf(v); !ok {
			return sema.ConstValue{}, false
		}
	}
	toInt := func() int32 {
		if n.rank >= 2 {
			return saturatingI32(n.f)
		}
		return int32(n.i)
	}
	switch name {
	case "toByte":
		return constOf(sema.ConstByte, int64(int8(toInt()))), true
	case "toShort":
		return constOf(sema.ConstShort, int64(int16(toInt()))), true
	case "toChar":
		return constOf(sema.ConstChar, int64(uint16(toInt()))), true
	case "toInt":
		return constInt(int64(toInt())), true
	case "toLong":
		return constOf(sema.ConstLong, n.asI64()), true
	case "toFloat":
		switch n.rank {
		case 2, 3:
			return constFloat(float32(n.f)), true
		}
		return constFloat(float32(n.i)), true
	case "toDouble":
		if n.rank >= 2 {
			return constDouble(n.f), true
		}
		return constDouble(float64(n.i)), true
	}
	return sema.ConstValue{}, false
}

func intOp(op string, a64, b64 int64) (int64, bool) {
	a, b := int32(a64), int32(b64)
	var r int32
	switch op {
	case "plus":
		r = a + b
	case "minus":
		r = a - b
	case "times":
		r = a * b
	case "div", "rem", "floorDiv", "mod":
		if b == 0 {
			return 0, false
		}
		q, m := wrappingDiv32(a, b)
		switch op {
		case "div":
			r = q
		case "rem":
			r = m
		case "floorDiv":
			r = q
			if a%b != 0 && (a < 0) != (b < 0) {
				r--
			}
		default:
			r = m
			if r != 0 && (r < 0) != (b < 0) {
				r += b
			}
		}
	case "shl":
		r = a << (uint32(b) & 31)
	case "shr":
		r = a >> (uint32(b) & 31)
	case "ushr":
		r = int32(uint32(a) >> (uint32(b) & 31))
	case "and":
		r = a & b
	case "or":
		r = a | b
	case "xor":
		r = a ^ b
	default:
		return 0, false
	}
	return int64(r), true
}

func wrappingDiv32(a, b int32) (int32, int32) {
	if a == math.MinInt32 && b == -1 {
		return math.MinInt32, 0
	}
	return a / b, a % b
}

func longOp(op string, a, b int64) (int64, bool) {
	switch op {
	case "plus":
		return a + b, true
	case "minus":
		return a - b, true
	case "times":
		return a * b, true
	case "div", "rem", "floorDiv", "mod":
		if b == 0 {
			return 0, false
		}
		q, m := a/b, a%b
		if a == math.MinInt64 && b == -1 {
			q, m = math.MinInt64, 0
		}
		switch op {
		case "div":
			return q, true
		case "rem":
			return m, true
		case "floorDiv":
			if a%b != 0 && (a < 0) != (b < 0) {
				q--
			}
			return q, true
		}
		if m != 0 && (m < 0) != (b < 0) {
			m += b
		}
		return m, true
	case "shl":
		return a << (uint64(b) & 63), true
	case "shr":
		return a >> (uint64(b) & 63), true
	case "ushr":
		return int64(uint64(a) >> (uint64(b) & 63)), true
	case "and":
		return a & b, true
	case "or":
		return a | b, true
	case "xor":
		return a ^ b, true
	}
	return 0, false
}

func floatOp(op string, a, b float32) (float32, bool) {
	switch op {
	case "plus":
		return a + b, true
	case "minus":
		return a - b, true
	case "times":
		return a * b, true
	case "div":
		return a / b, true
	case "rem":
		return float32(math.Mod(float64(a), float64(b))), true
	}
	return 0, false
}

func doubleOp(op string, a, b float64) (float64, bool) {
	switch op {
	case "plus":
		return a + b, true
	case "minus":
		return a - b, true
	case "times":
		return a * b, true
	case "div":
		return a / b, true
	case "rem":
		return math.Mod(a, b), true
	}
	return 0, false
}

// earlyDeprecationsInProgress are the classes whose @Deprecated annotations are being resolved
// early (recursion guard: a source class named Deprecated annotated with @Deprecated).
var earlyDeprecationsInProgress progressSet[sema.ClassSymbol]

// earlyDeprecations are the @kotlin.Deprecated annotations of a non-local source class or type
// alias before this phase published its annotations (SUPERTYPES, TYPES). Upstream resolves
// @Deprecated and its arguments in COMPILER_REQUIRED_ANNOTATIONS, before SUPERTYPES, so the
// type resolution of later phases already sees the deprecation (isDeprecationLevelHidden in
// FirTypeCandidateCollector).
func earlyDeprecations(r *Resolver, sym sema.ClassSymbol) []sema.AnnotationValue {
	o := sym.Data().Origin
	if o.Kind != sema.OriginSource {
		return nil
	}
	file := r.HirFile(o.File)
	deprecated := sema.StandardClassIDs().Annotations.Deprecated
	var annotations []sema.ExprId
	for _, a := range file.Arena.Decl(o.Decl).Annotations {
		if call, ok := file.Arena.Expr(a).Kind.(*hir.AnnotationCall); ok && call.Callee == deprecated.ShortName() {
			annotations = append(annotations, a)
		}
	}
	if len(annotations) == 0 {
		return nil
	}
	var values []sema.AnnotationValue
	earlyDeprecationsInProgress.guarded(sym, func() {
		_, fileIdx := r.FileLoc(o.File)
		classes := headerContainingClasses(r, o.Session, fileIdx, o.Decl)
		cfg := &TypeResolutionConfiguration{Scopes: FileScopesOf(r, o.Session, fileIdx).Scopes, ContainingClasses: classes}
		tr := NewTypeResolver(r, o.Session, fileIdx, true)
		e := newEvaluator(r, o.Session, fileIdx, classes)
		for _, a := range annotations {
			if id, ok := tr.ResolveAnnotationType(cfg, a); ok && id == deprecated {
				if v, ok := e.annotationOf(file, a, deprecated); ok {
					values = append(values, v)
				}
			}
		}
	})
	return values
}

// HeaderConstantValue evaluates an annotation parameter default using the same constant
// evaluator as annotations.
func HeaderConstantValue(r *Resolver, symbol sema.CallableSymbol, code hir.Code, expected sema.TypeId) (sema.ConstValue, bool) {
	o := symbol.Data().Origin
	if o.Kind != sema.OriginSource {
		return sema.ConstValue{}, false
	}
	_, fileIdx := r.FileLoc(o.File)
	e := newEvaluator(r, o.Session, fileIdx, headerContainingClasses(r, o.Session, fileIdx, o.Decl))
	return e.eval(r.HirFile(o.File).Body(code.Body), code.Root, expected)
}

// StringConstant is the string value of a constant expression of a file (an element of
// @Suppress(names)), as the constant evaluation phase leaves it in an annotation argument.
func StringConstant(r *Resolver, session sema.SessionId, fileIdx uint32, body *hir.Body, x sema.ExprId) (string, bool) {
	v, ok := newEvaluator(r, session, fileIdx, nil).eval(body, x, 0)
	if !ok || v.Kind != sema.ConstString {
		return "", false
	}
	return v.S, true
}

func headerContainingClasses(r *Resolver, session sema.SessionId, fileIdx uint32, decl sema.DeclId) []sema.ClassSymbol {
	s := r.Session(session)
	parents := s.parents[fileIdx]
	symbols := &s.Sources.FileSymbols[fileIdx]
	var classes []sema.ClassSymbol
	for cur := parents[decl.Idx()]; cur != 0; cur = parents[cur.Idx()] {
		if x := symbols.Get(cur); x.Kind == DeclClass {
			classes = append(classes, x.Class)
		}
	}
	for i, j := 0, len(classes)-1; i < j; i, j = i+1, j-1 {
		classes[i], classes[j] = classes[j], classes[i]
	}
	return classes
}

// AnnotationClassOf is the class an annotation call of a file arena resolves to (after the
// annotation phase).
func (r *Resolver) AnnotationClassOf(session sema.SessionId, fileIdx uint32, a sema.ExprId) (sema.ClassId, bool) {
	m, ok := r.Session(session).annotationClasses[fileIdx].Get()
	if !ok {
		return 0, false
	}
	c, ok := m[a]
	return c, ok
}

// UseSiteTargets are the use-site targets of FirAnnotation.useSiteTargetsFromMetaAnnotation the
// declaration multiplexing reads.
type UseSiteTargets struct {
	ConstructorParameter, SetterParameter, Field, Property, Getter bool
}

// AllUseSiteTargets is DEFAULT_USE_SITE_TARGETS (every use-site target but FILE).
var AllUseSiteTargets = UseSiteTargets{true, true, true, true, true}

// UseSiteTargetsOfAnnotationClass is useSiteTargetsFromMetaAnnotation for an annotation of class
// (any class: one without @Target has the default use-site targets).
func UseSiteTargetsOfAnnotationClass(class sema.ClassSymbol) UseSiteTargets {
	target := sema.StandardClassIDs().Annotations.Target
	as, _ := class.Data().Annotations.Get()
	i := slices.IndexFunc(as, func(v sema.AnnotationValue) bool { return v.ClassId == target })
	if i < 0 {
		return AllUseSiteTargets
	}
	var names []string
	var collect func(v sema.ConstValue)
	collect = func(v sema.ConstValue) {
		switch v.Kind {
		case sema.ConstArray:
			for _, x := range v.Array {
				collect(x)
			}
		case sema.ConstEnum:
			names = append(names, v.Name.String())
		}
	}
	for _, arg := range as[i].Arguments {
		collect(arg.Value)
	}
	// USE_SITE_TARGET_NAME_MAP.
	has := func(n string) bool { return slices.Contains(names, n) }
	return UseSiteTargets{
		ConstructorParameter: has("VALUE_PARAMETER"),
		SetterParameter:      has("VALUE_PARAMETER"),
		Field:                has("FIELD"),
		Property:             has("PROPERTY"),
		Getter:               has("PROPERTY_GETTER"),
	}
}
