package inference

// Ports of crates/kestrel_resolve/src/inference/tests.rs (the cases the random script oracle
// does not reach: postponed atoms, fork bookkeeping, transactions, language versions) and a
// lambda with a type variable as expected type (stages 2 and 4 of the completer).

import (
	"slices"
	"testing"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

func cid(s string) sema.ClassId { return sema.ParseClassId(s) }
func cty(s string) sema.TypeId  { return sema.ClassType(cid(s), nil, false) }
func gen(s string, args ...sema.TypeId) sema.TypeId {
	ps := make([]sema.Projection, len(args))
	for i, a := range args {
		ps[i] = sema.InvariantOf(a)
	}
	return sema.ClassType(cid(s), ps, false)
}
func tp(name string) sema.TypeParamId {
	return sema.AllocTypeParam(sema.NewName(name), sema.Invariant, false)
}
func tpt(p sema.TypeParamId) sema.TypeId { return sema.TypeParameterType(p, false) }

func testEnv(version ts.LanguageVersion) *ts.MapEnv {
	e := ts.NewMapEnv()
	e.Features = func(f ts.LanguageFeature) bool { return f.IsEnabledByDefault(version) }
	add := func(name string, kind sema.ClassKind, m sema.Modality, params []sema.TypeParamId, supertypes ...sema.TypeId) {
		e.AddClass(cid(name), ts.ClassInfo{Like: sema.ClassLikeKind{Tag: sema.LikeClass, Class: kind}, Status: sema.Status{Visibility: sema.Public, Modality: m}}, params, supertypes)
	}
	any := cty("kotlin/Any")
	ser := cty("java/io/Serializable")
	add("kotlin/Any", sema.KindClass, sema.Open, nil)
	add("kotlin/Nothing", sema.KindClass, sema.Final, nil, any)
	add("kotlin/Unit", sema.KindObject, sema.Final, nil, any)
	add("java/io/Serializable", sema.KindInterface, sema.Abstract, nil, any)
	add("kotlin/Comparable", sema.KindInterface, sema.Abstract, []sema.TypeParamId{sema.AllocTypeParam(sema.NewName("T"), sema.In, false)}, any)
	add("kotlin/Number", sema.KindClass, sema.Abstract, nil, any, ser)
	add("kotlin/CharSequence", sema.KindInterface, sema.Abstract, nil, any)
	for _, n := range []string{"Int", "Long"} {
		add("kotlin/"+n, sema.KindClass, sema.Final, nil, cty("kotlin/Number"), gen("kotlin/Comparable", cty("kotlin/"+n)), ser)
	}
	add("kotlin/String", sema.KindClass, sema.Final, nil, gen("kotlin/Comparable", cty("kotlin/String")), cty("kotlin/CharSequence"), ser)
	fr := sema.AllocTypeParam(sema.NewName("R"), sema.Out, false)
	add("kotlin/Function", sema.KindInterface, sema.Abstract, []sema.TypeParamId{fr}, any)
	p1 := sema.AllocTypeParam(sema.NewName("P1"), sema.In, false)
	r1 := sema.AllocTypeParam(sema.NewName("R"), sema.Out, false)
	add("kotlin/Function1", sema.KindInterface, sema.Abstract, []sema.TypeParamId{p1, r1}, gen("kotlin/Function", tpt(r1)))
	add("test/Inv", sema.KindInterface, sema.Abstract, []sema.TypeParamId{tp("T")}, any)
	return e
}

func components(version ts.LanguageVersion) *Components {
	c := ts.NewContext(testEnv(version))
	return NewComponents(c, ts.NewApproximator(c))
}

// call is a candidate call: fresh variables for the callee's type parameters with their
// declared upper bounds (createToFreshVariableSubstitutorAndAddInitialConstraints).
type call struct {
	vars []sema.TypeVarId
	sub  *ts.ConeSubstitutorByMap
}

func newCall(s *System, params ...sema.TypeParamId) *call {
	c := s.Ctx()
	k := &call{}
	var m []ts.ParamSubstitution
	for _, p := range params {
		v := NewTypeParameterBasedTypeVariable(p)
		k.vars = append(k.vars, v)
		m = append(m, ts.ParamSubstitution{Param: p, Type: c.TypeVariableDefaultType(v)})
	}
	k.sub = ts.CreateSubstitutorByMap(m, false)
	for _, v := range k.vars {
		s.RegisterVariable(v)
	}
	for i, p := range params {
		for _, b := range c.GetUpperBounds(p) {
			s.AddSubtypeConstraint(c.TypeVariableDefaultType(k.vars[i]), k.subst(s, b), Position(PosDeclaredUpperBound))
		}
	}
	return k
}

func (k *call) subst(s *System, t sema.TypeId) sema.TypeId {
	if k.sub == nil {
		return t
	}
	return ts.SubstituteOrSelf(k.sub, s.Ctx(), t)
}

func (k *call) argument(s *System, arg, param sema.TypeId, n int) {
	s.AddSubtypeConstraint(arg, k.subst(s, param), ArgumentPosition(ElementRef(n)))
}

func fixedOf(t *testing.T, s *System, v sema.TypeVarId) sema.TypeId {
	t.Helper()
	r, ok := s.FixedTypeVariables().Get(v)
	if !ok {
		t.Fatalf("%s is not fixed", v.Data().DebugName)
	}
	return r
}

type fakeLambda struct {
	expected, input, output sema.TypeId
	analyzed                bool
}

func (l *fakeLambda) ExpectedType() sema.TypeId { return l.expected }
func (l *fakeLambda) Analyzed() bool            { return l.analyzed }
func (l *fakeLambda) Kind() AtomKind            { return AtomResolvedLambda }
func (l *fakeLambda) InputTypes() []sema.TypeId { return []sema.TypeId{l.input} }
func (l *fakeLambda) OutputType() sema.TypeId   { return l.output }

// lambdaHost analyzes its lambdas by adding `body type <: output`.
type lambdaHost struct {
	vars     []sema.TypeVarId
	atoms    []PostponedAtom
	bodyType sema.TypeId
	// analyzedWith is the parameter type seen by the lambda body at analysis.
	analyzedWith sema.TypeId
	transformed  int
}

func (h *lambdaHost) OrderedNotAnalyzedPostponedArguments() []PostponedAtom {
	var out []PostponedAtom
	for _, a := range h.atoms {
		if !a.Analyzed() {
			out = append(out, a)
		}
	}
	return out
}
func (h *lambdaHost) OrderedTypeVariables() []sema.TypeVarId {
	vs := slices.Clone(h.vars)
	for _, a := range h.atoms {
		if r, ok := a.(RevisableAtom); ok {
			vs = append(vs, r.RegisteredTypeVariables()...)
		}
	}
	return vs
}
func (h *lambdaHost) FindStatementOfFirstAtomWithVariable(sema.TypeVarId) (ElementRef, bool) {
	return 0, false
}
func (h *lambdaHost) FirstTopLevelAtomExpression() (ElementRef, bool) { return 0, true }
func (h *lambdaHost) Analyze(s *System, atom PostponedAtom, withPCLASession bool) {
	l := atom.(*fakeLambda)
	h.analyzedWith = ts.SubstituteOrSelf(s.BuildCurrentSubstitutor(), s.Ctx(), l.input)
	s.AddSubtypeConstraint(h.bodyType, l.output, ConstraintPosition{Kind: PosLambdaArgument, Element: 1, ReturnExpression: 2, HasReturnExpression: true})
	l.analyzed = true
}
func (h *lambdaHost) AnalyzeContextSensitiveAlternative(*System, PostponedAtom) { panic("unexpected") }
func (h *lambdaHost) AnalyzeStaticReceiverState(*System, StaticReceiverState)   { panic("unexpected") }
func (h *lambdaHost) FindFirstAtomWithExpectedTypeAsStaticReceiverForFixation(*System, []PostponedAtom, *DependencyProvider) (StaticReceiverState, bool, bool) {
	return nil, false, false
}

// TransformToResolvedLambda replaces the lambda with a resolved one whose input and output
// are the parameter and return types of the revised expected type.
func (h *lambdaHost) TransformToResolvedLambda(s *System, atom PostponedAtom, revised sema.TypeId) {
	h.transformed++
	args := revised.TypeArguments()
	in, _ := args[0].TypeOrNone()
	out, _ := args[len(args)-1].TypeOrNone()
	for i, a := range h.atoms {
		if a == atom {
			h.atoms[i] = &fakeLambda{expected: revised, input: in, output: out}
		}
	}
}
func (h *lambdaHost) IsIDEMode() bool { return false }

// fun <T, R> T.let(f: (T) -> R): R as "a".let { 1 }: T is fixed before the lambda is analyzed,
// then R from the lambda's return value.
func TestLambdaInputTypeIsFixedBeforeAnalysis(t *testing.T) {
	s := components(ts.Kotlin23).NewSystem(nil)
	tt, r := tp("T"), tp("R")
	k := newCall(s, tt, r)
	k.argument(s, cty("kotlin/String"), tpt(tt), 0)
	l := &fakeLambda{expected: k.subst(s, gen("kotlin/Function1", tpt(tt), tpt(r))), input: k.subst(s, tpt(tt)), output: k.subst(s, tpt(r))}
	h := &lambdaHost{vars: k.vars, atoms: []PostponedAtom{l}, bodyType: ts.CreateIntegerLiteralConstant(1, false, func(sema.TypeId) bool { return true })}
	s.AsConstraintSystemCompleterContext()
	s.Complete(CompletionFull, k.subst(s, tpt(r)), h, false)
	if s.HasContradiction() {
		t.Fatalf("contradiction: %v", s.Errors())
	}
	if !l.analyzed || h.analyzedWith != cty("kotlin/String") {
		t.Fatalf("lambda analyzed %v with %s", l.analyzed, sema.RenderType(h.analyzedWith))
	}
	if got := fixedOf(t, s, k.vars[0]); got != cty("kotlin/String") {
		t.Fatalf("T = %s", sema.RenderType(got))
	}
	if got := fixedOf(t, s, k.vars[1]); got != cty("kotlin/Int") {
		t.Fatalf("R = %s", sema.RenderType(got))
	}
	if s.NotFixedTypeVariables().Len() != 0 {
		t.Fatal("not fixed variables left")
	}
}

// revisableLambda is a lambda with a type variable as expected type: `{ x -> "" }`.
type revisableLambda struct {
	expected, revised sema.TypeId
	declared          []sema.TypeId
	hasDeclared       bool
	registered        []sema.TypeVarId
}

func (l *revisableLambda) ExpectedType() sema.TypeId                 { return l.expected }
func (l *revisableLambda) Analyzed() bool                            { return false }
func (l *revisableLambda) Kind() AtomKind                            { return AtomLambdaWithTypeVariableAsExpectedType }
func (l *revisableLambda) InputTypes() []sema.TypeId                 { return []sema.TypeId{l.expected} }
func (l *revisableLambda) OutputType() sema.TypeId                   { return 0 }
func (l *revisableLambda) RevisedExpectedType() sema.TypeId          { return l.revised }
func (l *revisableLambda) ReviseExpectedType(t sema.TypeId)          { l.revised = t }
func (l *revisableLambda) RegisteredTypeVariables() []sema.TypeVarId { return l.registered }
func (l *revisableLambda) AddRegisteredTypeVariables(vs []sema.TypeVarId) {
	l.registered = append(l.registered, vs...)
}
func (l *revisableLambda) NeedsResolution() bool { return false }
func (l *revisableLambda) CreateArgumentConstraintPosition() ConstraintPosition {
	return ArgumentPosition(3)
}
func (l *revisableLambda) IsFunctionExpression() bool                     { return false }
func (l *revisableLambda) IsFunctionExpressionWithReceiver() bool         { return false }
func (l *revisableLambda) ContextParameterCountOfFunctionExpression() int { return 0 }
func (l *revisableLambda) IsLambda() bool                                 { return true }
func (l *revisableLambda) IsSuspend() bool                                { return false }
func (l *revisableLambda) ParameterTypesFromDeclaration() ([]sema.TypeId, bool) {
	return l.declared, l.hasDeclared
}
func (l *revisableLambda) UpdateParameterTypesFromDeclaration(types []sema.TypeId, ok bool) {
	l.declared, l.hasDeclared = types, ok
}
func (l *revisableLambda) ExtractLambdaParameterTypesFromDeclaration() ([]sema.TypeId, bool) {
	// One parameter without a declared type.
	return []sema.TypeId{0}, true
}

// fun <T> id(x: T): T as val f: (Int) -> String = id { x -> "" }: the expected type T of the
// lambda is revised to Function1<_RP0, _R> from T's constraints (stage 2), _RP0 is fixed to Int
// (stage 3), the lambda transformed into a resolved one (stage 4) and analyzed; T is inferred
// as Function1<Int, String>.
func TestLambdaWithTypeVariableAsExpectedType(t *testing.T) {
	s := components(ts.Kotlin24).NewSystem(nil)
	tt := tp("T")
	k := newCall(s, tt)
	l := &revisableLambda{expected: k.subst(s, tpt(tt))}
	h := &lambdaHost{vars: k.vars, atoms: []PostponedAtom{l}, bodyType: cty("kotlin/String")}
	s.AddSubtypeConstraint(k.subst(s, tpt(tt)), gen("kotlin/Function1", cty("kotlin/Int"), cty("kotlin/String")), Position(PosExpectedType))
	s.AsConstraintSystemCompleterContext()
	s.Complete(CompletionFull, k.subst(s, tpt(tt)), h, false)
	if s.HasContradiction() {
		t.Fatalf("contradiction: %v", s.Errors())
	}
	if l.revised == 0 || h.transformed != 1 {
		t.Fatalf("revised %v, transformed %d", l.revised, h.transformed)
	}
	if len(l.registered) != 2 || l.registered[0].Data().DebugName.String() != "_RP0" || l.registered[1].Data().DebugName.String() != "_R" {
		t.Fatalf("registered %v", l.registered)
	}
	if want, got := gen("kotlin/Function1", cty("kotlin/Int"), cty("kotlin/String")), fixedOf(t, s, k.vars[0]); got != want {
		t.Fatalf("T = %s, want %s", sema.RenderType(got), sema.RenderType(want))
	}
}

// {Inv<Int> & Inv<String>} <: Inv<T> creates a fork point; the first successful branch wins.
func TestForkPointFromIntersectionSubtype(t *testing.T) {
	s := components(ts.Kotlin23).NewSystem(nil)
	tt := tp("T")
	k := newCall(s, tt)
	x := s.Ctx().IntersectTypes([]sema.TypeId{gen("test/Inv", cty("kotlin/Int")), gen("test/Inv", cty("kotlin/String"))})
	k.argument(s, x, gen("test/Inv", tpt(tt)), 0)
	if n := len(s.CurrentStorage().ConstraintsFromAllForkPoints); n != 1 || s.HasContradiction() {
		t.Fatalf("%d fork points, contradiction %v", n, s.HasContradiction())
	}
	s.AsConstraintSystemCompleterContext()
	s.Complete(CompletionFull, k.subst(s, tpt(tt)), &lambdaHost{vars: k.vars}, false)
	if len(s.CurrentStorage().ConstraintsFromAllForkPoints) != 0 || s.HasContradiction() {
		t.Fatalf("fork points left or contradiction: %v", s.Errors())
	}
	if got := fixedOf(t, s, k.vars[0]); got != cty("kotlin/Int") {
		t.Fatalf("T = %s", sema.RenderType(got))
	}
}

// Foo <: T? where T is in an invariant position: a fork between Foo <: T and Foo!! <: T (the
// less conservative Foo <: T is preferred); Kotlin 2.0 concludes Foo!! <: T directly.
func TestDnnForkForNullableTypeVariable(t *testing.T) {
	for _, c := range []struct {
		version ts.LanguageVersion
		forks   int
		dnn     bool
	}{{ts.Kotlin23, 1, false}, {ts.Kotlin20, 0, true}} {
		s := components(c.version).NewSystem(nil)
		tt, foo := tp("T"), tp("Foo")
		k := newCall(s, tt)
		if c.forks == 1 {
			k.vars[0].Data().ContainedInInvariantOrContravariantPositions.Store(true)
		}
		k.argument(s, tpt(foo), sema.TypeParameterType(tt, true), 0)
		if n := len(s.CurrentStorage().ConstraintsFromAllForkPoints); n != c.forks {
			t.Fatalf("%v: %d fork points", c.version, n)
		}
		s.AsConstraintSystemCompleterContext()
		s.Complete(CompletionFull, gen("test/Inv", k.subst(s, tpt(tt))), &lambdaHost{vars: k.vars}, false)
		want := tpt(foo)
		if c.dnn {
			want = sema.DefinitelyNotNullType(tpt(foo))
		}
		if got := fixedOf(t, s, k.vars[0]); got != want || s.HasContradiction() {
			t.Fatalf("%v: T = %s, errors %v", c.version, sema.RenderType(got), s.Errors())
		}
	}
}

// A compatibility check leaves the system unchanged (transactions).
func TestCompatibilityCheckIsRolledBack(t *testing.T) {
	s := components(ts.Kotlin23).NewSystem(nil)
	tt := tp("T")
	k := newCall(s, tt)
	k.argument(s, cty("kotlin/String"), tpt(tt), 0)
	tv := s.Ctx().TypeVariableDefaultType(k.vars[0])
	vwc, _ := s.NotFixedTypeVariables().Get(k.vars[0])
	before, initialBefore := vwc.RawConstraintsCount(), len(s.CurrentStorage().InitialConstraints)
	if s.IsSubtypeConstraintCompatible(tv, cty("kotlin/Int")) || !s.IsSubtypeConstraintCompatible(tv, cty("kotlin/CharSequence")) || s.HasContradiction() {
		t.Fatal("unexpected compatibility")
	}
	vwc, _ = s.NotFixedTypeVariables().Get(k.vars[0])
	if vwc.RawConstraintsCount() != before || len(s.CurrentStorage().InitialConstraints) != initialBefore {
		t.Fatal("the check was not rolled back")
	}
	if !s.AddSubtypeConstraintIfCompatible(tv, cty("kotlin/CharSequence"), Position(PosExpectedType)) ||
		s.AddSubtypeConstraintIfCompatible(tv, cty("kotlin/Int"), Position(PosExpectedType)) || s.HasContradiction() {
		t.Fatal("unexpected conditional addition")
	}
}

// T <: String and String <: T become T == String.
func TestLowerAndUpperWithSameTypeBecomeEquality(t *testing.T) {
	s := components(ts.Kotlin23).NewSystem(nil)
	k := newCall(s, tp("T"))
	tv := s.Ctx().TypeVariableDefaultType(k.vars[0])
	s.AddSubtypeConstraint(cty("kotlin/String"), tv, ArgumentPosition(0))
	s.AddSubtypeConstraint(tv, cty("kotlin/String"), Position(PosExpectedType))
	vwc, _ := s.NotFixedTypeVariables().Get(k.vars[0])
	if !slices.ContainsFunc(vwc.Constraints().Items, func(c *Constraint) bool { return c.Kind == Equality && c.Type == cty("kotlin/String") }) {
		t.Fatalf("constraints %v", vwc.Constraints().Items)
	}
}
