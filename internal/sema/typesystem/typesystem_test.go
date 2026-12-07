package typesystem

// Port of crates/kestrel_sema/src/typesystem/tests.rs: the type system over a small hand-built
// class hierarchy.

import (
	"testing"

	. "github.com/agatan/kestrel/internal/sema"
)

func id(s string) ClassId                       { return ParseClassId(s) }
func ty(c string) TypeId                        { return ClassType(id(c), nil, false) }
func nty(c string) TypeId                       { return ClassType(id(c), nil, true) }
func gen(c string, args ...Projection) TypeId   { return ClassType(id(c), args, false) }
func inv(t TypeId) Projection                   { return InvariantOf(t) }
func out(t TypeId) Projection                   { return OutOf(t) }
func in_(t TypeId) Projection                   { return InOf(t) }
func tpt(p TypeParamId) TypeId                  { return TypeParameterType(p, false) }
func flex(l, u TypeId) TypeId                   { return FlexibleType(l, u) }
func tp(name string, v Variance) TypeParamId    { return AllocTypeParam(NewName(name), v, false) }
func list(t TypeId) TypeId                      { return gen("kotlin/collections/List", inv(t)) }
func mlist(t TypeId) TypeId                     { return gen("kotlin/collections/MutableList", inv(t)) }
func setBounds(p TypeParamId, bounds ...TypeId) { p.Data().Bounds.Set(bounds) }

type fx struct {
	env            *MapEnv
	t, n, boundedB TypeParamId
	ctx            Context
}

func (f *fx) sub(a, b TypeId) bool { return IsSubtypeOf(f.ctx.NewTypeCheckerState(false, false), a, b) }
func (f *fx) eq(a, b TypeId) bool  { return EqualTypes(f.ctx.NewTypeCheckerState(false, false), a, b) }

func classInfo(kind ClassKind, m Modality) ClassInfo {
	return ClassInfo{Like: ClassLikeKind{Tag: LikeClass, Class: kind}, Status: Status{Visibility: Public, Modality: m}}
}

func fixture() *fx {
	env := NewMapEnv()
	add := func(name string, kind ClassKind, m Modality, params []TypeParamId, supertypes ...TypeId) {
		env.AddClass(id(name), classInfo(kind, m), params, supertypes)
	}
	any, serializable := ty("kotlin/Any"), ty("java/io/Serializable")
	add("kotlin/Any", KindClass, Open, nil)
	add("kotlin/Nothing", KindClass, Final, nil, any)
	add("java/io/Serializable", KindInterface, Abstract, nil, any)
	add("kotlin/Comparable", KindInterface, Abstract, []TypeParamId{tp("T", In)}, any)
	add("kotlin/Number", KindClass, Abstract, nil, any, serializable)
	add("kotlin/CharSequence", KindInterface, Abstract, nil, any)
	for _, n := range []string{"Int", "Long", "Short", "Byte"} {
		name := "kotlin/" + n
		add(name, KindClass, Final, nil, ty("kotlin/Number"), gen("kotlin/Comparable", inv(ty(name))), serializable)
	}
	add("kotlin/String", KindClass, Final, nil, gen("kotlin/Comparable", inv(ty("kotlin/String"))), ty("kotlin/CharSequence"), serializable)
	itT := tp("T", Out)
	add("kotlin/collections/Iterable", KindInterface, Abstract, []TypeParamId{itT}, any)
	collE := tp("E", Out)
	add("kotlin/collections/Collection", KindInterface, Abstract, []TypeParamId{collE}, gen("kotlin/collections/Iterable", inv(tpt(collE))))
	listE := tp("E", Out)
	add("kotlin/collections/List", KindInterface, Abstract, []TypeParamId{listE}, gen("kotlin/collections/Collection", inv(tpt(listE))))
	mitT := tp("T", Invariant)
	add("kotlin/collections/MutableIterable", KindInterface, Abstract, []TypeParamId{mitT}, gen("kotlin/collections/Iterable", inv(tpt(mitT))))
	mcollE := tp("E", Invariant)
	add("kotlin/collections/MutableCollection", KindInterface, Abstract, []TypeParamId{mcollE},
		gen("kotlin/collections/Collection", inv(tpt(mcollE))), gen("kotlin/collections/MutableIterable", inv(tpt(mcollE))))
	mlistE := tp("E", Invariant)
	add("kotlin/collections/MutableList", KindInterface, Abstract, []TypeParamId{mlistE},
		gen("kotlin/collections/List", inv(tpt(mlistE))), gen("kotlin/collections/MutableCollection", inv(tpt(mlistE))))
	alistE := tp("E", Invariant)
	add("test/ArrayList", KindClass, Open, []TypeParamId{alistE}, gen("kotlin/collections/MutableList", inv(tpt(alistE))))
	// kotlin.Enum<E : Enum<E>> : Comparable<E>
	enumE := tp("E", Invariant)
	setBounds(enumE, gen("kotlin/Enum", inv(tpt(enumE))))
	add("kotlin/Enum", KindClass, Abstract, []TypeParamId{enumE}, any, gen("kotlin/Comparable", inv(tpt(enumE))))
	add("test/Color", KindEnumClass, Final, nil, gen("kotlin/Enum", inv(ty("test/Color"))))
	add("test/Size", KindEnumClass, Final, nil, gen("kotlin/Enum", inv(ty("test/Size"))))
	add("test/Inv", KindInterface, Abstract, []TypeParamId{tp("T", Invariant)}, any)
	add("test/Out", KindInterface, Abstract, []TypeParamId{tp("T", Out)}, any)
	add("test/In", KindInterface, Abstract, []TypeParamId{tp("T", In)}, any)
	add("test/Base", KindClass, Open, nil, any)
	add("test/Derived", KindClass, Final, nil, ty("test/Base"))
	add("test/Other", KindClass, Final, nil, ty("test/Base"))
	boundedB := tp("B", Invariant)
	setBounds(boundedB, ty("kotlin/CharSequence"))
	add("test/Bounded", KindInterface, Abstract, []TypeParamId{boundedB}, any)
	// class StringList : List<String>
	add("test/StringList", KindClass, Final, nil, gen("kotlin/collections/List", inv(ty("kotlin/String"))))
	env.AddAlias(id("test/Str"), ty("kotlin/String"))
	t := tp("T", Invariant)
	n := tp("N", Invariant)
	setBounds(n, ty("kotlin/Number"))
	return &fx{env: env, t: t, n: n, boundedB: boundedB, ctx: NewContext(env)}
}

func check(t *testing.T, ok bool, what string) {
	t.Helper()
	if !ok {
		t.Error(what)
	}
}

func checkType(t *testing.T, got, want TypeId, what string) {
	t.Helper()
	if got != want {
		t.Errorf("%s: %v, want %v", what, RenderType(got), RenderType(want))
	}
}

func TestClassSubtypingAndNullability(t *testing.T) {
	f := fixture()
	i, number, any, str, nothing := ty("kotlin/Int"), ty("kotlin/Number"), ty("kotlin/Any"), ty("kotlin/String"), ty("kotlin/Nothing")
	check(t, f.sub(i, number), "Int <: Number")
	check(t, f.sub(i, any), "Int <: Any")
	check(t, f.sub(i, nty("kotlin/Any")), "Int <: Any?")
	check(t, !f.sub(i, str), "Int !<: String")
	check(t, !f.sub(nty("kotlin/Int"), any), "Int? !<: Any")
	check(t, f.sub(nty("kotlin/Int"), nty("kotlin/Number")), "Int? <: Number?")
	check(t, f.sub(nothing, i), "Nothing <: Int")
	check(t, f.sub(nty("kotlin/Nothing"), nty("kotlin/Int")), "Nothing? <: Int?")
	check(t, !f.sub(nty("kotlin/Nothing"), i), "Nothing? !<: Int")
	check(t, f.sub(ty("test/Derived"), ty("test/Base")), "Derived <: Base")
	check(t, !f.sub(ty("test/Base"), ty("test/Derived")), "Base !<: Derived")
	check(t, f.sub(str, ty("java/io/Serializable")), "String <: Serializable")
}

func TestGenericVariance(t *testing.T) {
	f := fixture()
	i, number, any := ty("kotlin/Int"), ty("kotlin/Number"), ty("kotlin/Any")
	check(t, f.sub(list(i), list(number)), "List<Int> <: List<Number>")
	check(t, !f.sub(list(number), list(i)), "List<Number> !<: List<Int>")
	check(t, !f.sub(mlist(i), mlist(number)), "MutableList<Int> !<: MutableList<Number>")
	check(t, f.sub(mlist(i), mlist(i)), "MutableList<Int> <: itself")
	check(t, f.sub(mlist(i), list(number)), "MutableList<Int> <: List<Number>")
	check(t, f.sub(mlist(i), gen("kotlin/collections/Collection", inv(nty("kotlin/Any")))), "MutableList<Int> <: Collection<Any?>")
	check(t, f.sub(gen("test/ArrayList", inv(i)), gen("kotlin/collections/Iterable", inv(number))), "ArrayList<Int> <: Iterable<Number>")
	check(t, f.sub(gen("test/In", inv(number)), gen("test/In", inv(i))), "In<Number> <: In<Int>")
	check(t, !f.sub(gen("test/In", inv(i)), gen("test/In", inv(number))), "In<Int> !<: In<Number>")
	check(t, f.sub(gen("test/Inv", inv(i)), gen("test/Inv", out(number))), "Inv<Int> <: Inv<out Number>")
	check(t, !f.sub(gen("test/Inv", inv(i)), gen("test/Inv", in_(number))), "Inv<Int> !<: Inv<in Number>")
	check(t, f.sub(gen("test/Inv", inv(number)), gen("test/Inv", in_(i))), "Inv<Number> <: Inv<in Int>")
	check(t, f.sub(gen("test/Inv", inv(i)), gen("test/Inv", StarProjection)), "Inv<Int> <: Inv<*>")
	check(t, f.sub(gen("test/Inv", out(i)), gen("test/Inv", out(number))), "Inv<out Int> <: Inv<out Number>")
	check(t, !f.sub(gen("test/Inv", out(number)), gen("test/Inv", inv(number))), "Inv<out Number> !<: Inv<Number>")
	// List<*> = List<out Any?>
	check(t, f.sub(gen("kotlin/collections/List", StarProjection), list(nty("kotlin/Any"))), "List<*> <: List<Any?>")
	check(t, !f.sub(gen("kotlin/collections/List", StarProjection), list(any)), "List<*> !<: List<Any>")
	check(t, f.sub(ty("test/StringList"), list(ty("kotlin/CharSequence"))), "StringList <: List<CharSequence>")
	// Comparable<in T>
	check(t, f.sub(i, gen("kotlin/Comparable", inv(i))), "Int <: Comparable<Int>")
	check(t, !f.sub(i, gen("kotlin/Comparable", inv(number))), "Int !<: Comparable<Number>")
	check(t, f.sub(i, gen("kotlin/Comparable", StarProjection)), "Int <: Comparable<*>")
	check(t, f.sub(ty("test/Color"), gen("kotlin/Comparable", inv(ty("test/Color")))), "Color <: Comparable<Color>")
	check(t, f.eq(list(i), list(i)), "List<Int> == List<Int>")
	check(t, !f.eq(list(i), list(number)), "List<Int> != List<Number>")
}

func TestFlexibleTypes(t *testing.T) {
	f := fixture()
	c := f.ctx
	str := ty("kotlin/String")
	fs := flex(str, nty("kotlin/String"))
	check(t, f.sub(fs, str), "String! <: String")
	check(t, f.sub(nty("kotlin/String"), fs), "String? <: String!")
	check(t, f.sub(fs, nty("kotlin/CharSequence")), "String! <: CharSequence?")
	check(t, f.eq(fs, str), "String! == String")
	check(t, f.eq(fs, nty("kotlin/String")), "String! == String?")
	check(t, !StrictEqualTypes(c, fs, str), "String! strictly != String")
	check(t, c.IsTriviallyFlexible(fs), "String! is trivial")
	checkType(t, c.WithNullability(fs, true), nty("kotlin/String"), "String!.withNullability(true)")
	checkType(t, c.WithNullability(fs, false), str, "String!.withNullability(false)")
	i := ty("kotlin/Int")
	ml := flex(mlist(i), list(i).WithMarkedNullable(true))
	check(t, f.sub(ml, list(ty("kotlin/Number"))), "(Mutable)List<Int> <: List<Number>")
	check(t, f.sub(mlist(i), ml), "MutableList<Int> <: (Mutable)List<Int>")
	check(t, f.sub(list(i), ml), "List<Int> <: (Mutable)List<Int>")
	check(t, !c.IsTriviallyFlexible(ml), "(Mutable)List is not trivial")
	checkType(t, c.CreateFlexibleType(str, str), str, "String..String")
}

func TestTypeParametersAndDefinitelyNotNull(t *testing.T) {
	f := fixture()
	c := f.ctx
	tt, n := tpt(f.t), tpt(f.n)
	check(t, f.sub(n, ty("kotlin/Number")), "N <: Number")
	check(t, f.sub(n, ty("kotlin/Any")), "N <: Any")
	check(t, !f.sub(n.WithMarkedNullable(true), ty("kotlin/Number")), "N? !<: Number")
	check(t, !f.sub(tt, ty("kotlin/Any")), "T !<: Any")
	check(t, f.sub(tt, nty("kotlin/Any")), "T <: Any?")
	check(t, f.sub(tt, tt.WithMarkedNullable(true)), "T <: T?")
	check(t, c.CanBeNull(tt, true), "T can be null")
	check(t, !c.CanBeNull(n, true), "N cannot be null")
	dnn := c.MakeDefinitelyNotNullOrNotNull(tt, false)
	check(t, dnn.Kind() == KDefinitelyNotNull, "T & Any")
	check(t, f.sub(dnn, tt), "T & Any <: T")
	check(t, f.sub(dnn, ty("kotlin/Any")), "T & Any <: Any")
	check(t, !f.sub(tt, dnn), "T !<: T & Any")
	check(t, !c.CanBeNull(dnn, true), "T & Any cannot be null")
	checkType(t, c.WithNullability(dnn, true), tt.WithMarkedNullable(true), "(T & Any)?")
	checkType(t, c.MakeDefinitelyNotNullOrNotNull(n, false), n, "N is already not null")
	checkType(t, c.MakeDefinitelyNotNullOrNotNull(nty("kotlin/String"), false), ty("kotlin/String"), "String? & Any")
	tf := flex(tt, tt.WithMarkedNullable(true))
	check(t, !f.sub(tf, dnn), "T! !<: T & Any")
	check(t, IsSubtypeOf(NewTypeCheckerState(c, false, false, true, NoHooks{}), tf, dnn), "T! <: T & Any with dnnTypesEqualToFlexible")
}

func capturedArg(t TypeId) TypeId { return t.TypeArguments()[0].Type }

func TestCapturedTypes(t *testing.T) {
	f := fixture()
	c := f.ctx
	i, number := ty("kotlin/Int"), ty("kotlin/Number")
	capturedInv, ok := c.CaptureFromExpression(gen("test/Inv", out(number)))
	check(t, ok, "Inv<out Number> captured")
	capT := capturedArg(capturedInv)
	cc, ok := c.AsCapturedType(capT)
	check(t, ok && c.CaptureStatus(cc) == CaptureFromExpression, "captured from expression")
	// supertypes = intersect(Any?, Number) = [Number]
	check(t, len(cc.Supertypes()) == 1 && cc.Supertypes()[0] == number, "supertypes [Number]")
	check(t, f.sub(capT, number), "C <: Number")
	check(t, !f.sub(number, capT), "Number !<: C")
	check(t, f.sub(capturedInv, gen("test/Inv", out(number))), "Inv<C> <: Inv<out Number>")
	check(t, !f.sub(capturedInv, gen("test/Inv", inv(number))), "Inv<C> !<: Inv<Number>")
	check(t, f.sub(capturedInv, gen("test/Inv", inv(capT))), "Inv<C> <: Inv<C>")
	capturedIn, _ := c.CaptureFromExpression(gen("test/Inv", in_(i)))
	capIn := capturedArg(capturedIn)
	check(t, f.sub(i, capIn), "Int <: Captured(in Int)")
	check(t, !f.sub(number, capIn), "Number !<: Captured(in Int)")
	check(t, f.sub(capIn, nty("kotlin/Any")), "Captured(in Int) <: Any?")
	check(t, !f.sub(capIn, ty("kotlin/Any")), "Captured(in Int) !<: Any")
	capturedStar, _ := c.CaptureFromExpression(gen("test/Bounded", StarProjection))
	capStar := capturedArg(capturedStar)
	cs, _ := c.AsCapturedType(capStar)
	check(t, len(cs.Supertypes()) == 1 && cs.Supertypes()[0] == ty("kotlin/CharSequence"), "Captured(*) supertypes [CharSequence]")
	check(t, c.CapturedTypeParameter(cs) == f.boundedB, "captured type parameter")
	check(t, f.sub(capStar, ty("kotlin/CharSequence")), "Captured(*) <: CharSequence")
	_, ok = c.CaptureFromExpression(gen("test/Inv", inv(i)))
	check(t, !ok, "invariant arguments are not captured")
	check(t, f.sub(gen("test/Inv", out(i)), gen("test/Inv", out(number))), "Inv<out Int> <: Inv<out Number>")
}

func TestSelfTypesWithStarProjections(t *testing.T) {
	f := fixture()
	color := ty("test/Color")
	enumStar := gen("kotlin/Enum", StarProjection)
	check(t, f.sub(color, enumStar), "Color <: Enum<*>")
	check(t, f.sub(color, gen("kotlin/Enum", inv(color))), "Color <: Enum<Color>")
	check(t, !f.sub(color, gen("kotlin/Enum", inv(ty("test/Size")))), "Color !<: Enum<Size>")
	captured, _ := f.ctx.CaptureFromExpression(enumStar)
	capT := capturedArg(captured)
	cc, _ := f.ctx.AsCapturedType(capT)
	s := cc.Supertypes()
	check(t, len(s) == 1 && s[0] == gen("kotlin/Enum", inv(capT)), "supertypes [Enum<C>]")
	check(t, f.sub(capT, enumStar), "C <: Enum<*>")
}

func TestIntersectionTypes(t *testing.T) {
	f := fixture()
	c := f.ctx
	i, number, str, cs := ty("kotlin/Int"), ty("kotlin/Number"), ty("kotlin/String"), ty("kotlin/CharSequence")
	checkType(t, IntersectTypes(c, []TypeId{i, number}, 0), i, "Int & Number")
	checkType(t, IntersectTypes(c, []TypeId{cs, str}, 0), str, "CharSequence & String")
	cmpInt := gen("kotlin/Comparable", inv(i))
	it := IntersectTypes(c, []TypeId{number, cmpInt}, 0)
	check(t, it.Kind() == KIntersection, "Number & Comparable<Int> is an intersection")
	check(t, f.sub(it, number), "it <: Number")
	check(t, f.sub(it, cmpInt), "it <: Comparable<Int>")
	check(t, !f.sub(number, it), "Number !<: it")
	check(t, f.sub(i, it), "Int <: it")
	check(t, !f.sub(ty("kotlin/Long"), it), "Long !<: it")
	checkType(t, IntersectTypes(c, []TypeId{nty("kotlin/Number"), cmpInt}, 0), it, "Number? & Comparable<Int>")
	it3 := IntersectTypes(c, []TypeId{nty("kotlin/Number"), cmpInt.WithMarkedNullable(true)}, 0)
	check(t, f.sub(nty("kotlin/Int"), it3), "Int? <: it3")
	checkType(t, IntersectTypes(c, []TypeId{it, ty("java/io/Serializable")}, 0), it, "flattening drops Serializable")
	it4 := IntersectTypes(c, []TypeId{it, cs}, 0)
	check(t, it4.Kind() == KIntersection && len(it4.Data().Types()) == 3, "three components")
	checkType(t, IntersectTypes(c, []TypeId{flex(str, nty("kotlin/String")), cs}, 0), str, "String! & CharSequence")
}

func TestIntegerLiteralTypes(t *testing.T) {
	f := fixture()
	c := f.ctx
	ilt := CreateIntegerLiteralConstant(1, false, func(TypeId) bool { return true })
	check(t, ilt.Kind() == KIntegerLiteral, "ILT")
	i, long, byt := ty("kotlin/Int"), ty("kotlin/Long"), ty("kotlin/Byte")
	check(t, f.sub(ilt, i), "ILT <: Int")
	check(t, f.sub(ilt, long), "ILT <: Long")
	check(t, f.sub(ilt, byt), "ILT <: Byte")
	check(t, f.sub(ilt, ty("kotlin/Number")), "ILT <: Number")
	check(t, f.sub(ilt, gen("kotlin/Comparable", StarProjection)), "ILT <: Comparable<*>")
	check(t, !f.sub(ilt, ty("kotlin/String")), "ILT !<: String")
	check(t, f.sub(i, ilt), "Int <: ILT")
	checkType(t, GetApproximatedIntegerLiteralType(ilt, 0), i, "approximated")
	checkType(t, GetApproximatedIntegerLiteralType(ilt, long), long, "approximated to Long")
	checkType(t, GetApproximatedIntegerLiteralType(ilt, ty("kotlin/String")), i, "approximated with String expected")
	checkType(t, CreateIntegerLiteralConstant(3_000_000_000, false, func(TypeId) bool { return true }), long, "3e9 is Long")
	big := CreateIntegerLiteralConstant(1000, false, func(TypeId) bool { return true })
	p := c.PossibleIntegerTypes(big)
	check(t, len(p) == 3 && p[0] == i && p[1] == long && p[2] == ty("kotlin/Short"), "possible types of 1000")
	checkType(t, IntersectTypes(c, []TypeId{ilt, long}, 0), long, "ILT & Long")
	r, ok := c.FindCommonIntegerLiteralTypesSuperType([]TypeId{ilt, long})
	check(t, ok && r == long, "common ILT supertype")
	a := NewApproximator(c)
	r, ok = a.ApproximateToSuperType(list(ilt), Conf{Kind: ConfFinalApproximationAfterResolutionAndInference})
	check(t, ok && r == list(i), "List<ILT> approximated")
	r, ok = a.ApproximateToSuperType(ilt, Conf{Kind: ConfTopLevelIntegerLiteralTypeApproximationWithExpectedType, ExpectedTypeForILT: long})
	check(t, ok && r == long, "ILT with expected Long")
}

func TestSubstitution(t *testing.T) {
	f := fixture()
	c := f.ctx
	tt, str := tpt(f.t), ty("kotlin/String")
	s := CreateSubstitutorByMap([]ParamSubstitution{{f.t, str}}, false)
	checkType(t, s.SubstituteOrSelf(c, list(tt)), list(str), "List<T>")
	checkType(t, s.SubstituteOrSelf(c, tt.WithMarkedNullable(true)), nty("kotlin/String"), "T?")
	checkType(t, s.SubstituteOrSelf(c, gen("test/Inv", out(tt))), gen("test/Inv", out(str)), "Inv<out T>")
	_, ok := s.SubstituteOrNull(c, ty("kotlin/Int"))
	check(t, !ok, "Int unchanged")
	dnn := c.MakeDefinitelyNotNullOrNotNull(tt, false)
	s2 := CreateSubstitutorByMap([]ParamSubstitution{{f.t, nty("kotlin/String")}}, false)
	checkType(t, s2.SubstituteOrSelf(c, dnn), str, "T & Any with T -> String?")
	checkType(t, s.SubstituteOrSelf(c, flex(tt, tt.WithMarkedNullable(true))), flex(str, nty("kotlin/String")), "T!")
	check(t, CreateSubstitutorByMap([]ParamSubstitution{{f.t, tt}}, false) == nil, "identical substitution is Empty")
}

func TestCommonSupertypes(t *testing.T) {
	f := fixture()
	c := f.ctx
	i, long, number, str, any := ty("kotlin/Int"), ty("kotlin/Long"), ty("kotlin/Number"), ty("kotlin/String"), ty("kotlin/Any")
	serializable := ty("java/io/Serializable")
	cst := func(ts ...TypeId) TypeId { return CommonSuperType(c, ts) }
	it := func(ts ...TypeId) TypeId { return IntersectTypes(c, ts, 0) }
	checkType(t, cst(i, number), number, "CST(Int, Number)")
	checkType(t, cst(i, nty("kotlin/Number")), nty("kotlin/Number"), "CST(Int, Number?)")
	checkType(t, cst(ty("test/Derived"), ty("test/Other")), ty("test/Base"), "CST(Derived, Other)")
	checkType(t, cst(ty("test/Base"), ty("kotlin/Nothing")), ty("test/Base"), "CST(Base, Nothing)")
	checkType(t, cst(ty("test/Derived"), nty("kotlin/Nothing")), nty("test/Derived"), "CST(Derived, Nothing?)")
	checkType(t, cst(list(i), list(str)), gen("kotlin/collections/List", inv(it(gen("kotlin/Comparable", inv(it(i, str))), serializable))), "CST(List<Int>, List<String>)")
	checkType(t, cst(mlist(i), mlist(i)), mlist(i), "CST(MutableList<Int> x2)")
	checkType(t, cst(mlist(i), mlist(long)), gen("kotlin/collections/MutableList", out(cst(i, long))), "CST(MutableList<Int>, MutableList<Long>)")
	is := cst(i, str)
	check(t, is.Kind() == KIntersection && len(is.Data().Types()) == 2 && containsType(is.Data().Types(), serializable), "CST(Int, String) = Comparable<Int & String> & Serializable")
	check(t, f.sub(i, is) && f.sub(str, is), "Int, String <: CST")
	a := NewApproximator(c)
	r, ok := a.ApproximateToSuperType(is, Conf{Kind: ConfLocalDeclaration})
	check(t, ok && r == it(gen("kotlin/Comparable", StarProjection), serializable), "local declaration approximation")
	r, ok = a.ApproximateToSuperType(is, SaveAnonymousTypes)
	check(t, ok && r == any, "public declaration approximation")
	il := cst(i, long)
	check(t, f.sub(il, number) && f.sub(i, il) && f.sub(long, il), "CST(Int, Long)")
	check(t, c.IsFlexible(cst(flex(str, nty("kotlin/String")), i)), "CST(String!, Int) is flexible")
	check(t, f.sub(cst(ty("test/Color"), ty("test/Size")), gen("kotlin/Enum", StarProjection)), "CST(Color, Size) <: Enum<*>")
}

func TestApproximationOfCapturedTypes(t *testing.T) {
	f := fixture()
	c := f.ctx
	a := NewApproximator(c)
	conf := Conf{Kind: ConfFinalApproximationAfterResolutionAndInference}
	i, number := ty("kotlin/Int"), ty("kotlin/Number")
	approx := func(x TypeId, conf Conf) (TypeId, bool) { return a.ApproximateToSuperType(x, conf) }
	expect := func(x TypeId, conf Conf, want TypeId, what string) {
		t.Helper()
		r, ok := approx(x, conf)
		if want == 0 {
			check(t, !ok, what+": unchanged")
			return
		}
		check(t, ok, what+": approximated")
		checkType(t, r, want, what)
	}
	captured, _ := c.CaptureFromExpression(gen("test/Inv", out(number)))
	expect(captured, conf, gen("test/Inv", out(number)), "Inv<C>")
	capT := capturedArg(captured)
	expect(list(capT), conf, list(number), "List<C>")
	expect(capT, conf, number, "C")
	r, ok := a.ApproximateToSubType(capT, conf)
	check(t, ok && r == ty("kotlin/Nothing"), "C to subtype")
	capturedIn, _ := c.CaptureFromExpression(gen("test/Inv", in_(i)))
	expect(capturedIn, conf, gen("test/Inv", in_(i)), "Inv<Captured(in Int)>")
	capturedStar, _ := c.CaptureFromExpression(gen("test/Bounded", StarProjection))
	expect(capturedStar, conf, gen("test/Bounded", StarProjection), "Bounded<Captured(*)>")
	expect(list(capturedArg(capturedStar)), conf, list(ty("kotlin/CharSequence")), "List<Captured(*)>")
	expect(capT.WithMarkedNullable(true), conf, nty("kotlin/Number"), "C?")
	forSubtyping, _ := c.CaptureFromArguments(gen("test/Inv", out(number)), CaptureForSubtyping)
	expect(forSubtyping, conf, 0, "FOR_SUBTYPING with the final configuration")
	expect(forSubtyping, Conf{Kind: ConfSubtypeCapturedTypesApproximation}, gen("test/Inv", out(number)), "FOR_SUBTYPING")
	expect(list(i), conf, 0, "List<Int>")
	enumCaptured, _ := c.CaptureFromExpression(gen("kotlin/Enum", StarProjection))
	expect(enumCaptured, conf, gen("kotlin/Enum", StarProjection), "Enum<Captured(*)>")
}

func TestTypeAliasExpansion(t *testing.T) {
	f := fixture()
	c := f.ctx
	s := ty("test/Str")
	check(t, f.sub(s, ty("kotlin/CharSequence")), "Str <: CharSequence")
	check(t, f.sub(ty("kotlin/String"), s), "String <: Str")
	check(t, f.eq(s, ty("kotlin/String")), "Str == String")
	check(t, c.IsMarkedNullable(nty("test/Str")), "Str? is nullable")
	check(t, c.TypeConstructor(s) == c.TypeConstructor(ty("kotlin/String")), "same constructor")
	check(t, !f.sub(nty("test/Str"), ty("kotlin/String")), "Str? !<: String")
}

func TestErrorTypes(t *testing.T) {
	f := fixture()
	c := f.ctx
	e := c.CreateErrorType("x", 0)
	check(t, !f.sub(e, ty("kotlin/Int")), "error !<: Int")
	check(t, f.sub(e, e), "error <: itself")
	check(t, IsSubtypeOfCtx(c, e, ty("kotlin/Int"), true), "error <: Int when equal to anything")
	check(t, c.CanBeNull(e, true), "error can be null")
}

func TestAttributeCombination(t *testing.T) {
	flags := func(x uint16) *Attrs { return &Attrs{Flags: x} }
	ext, none := flags(AttrExtensionFunctionType), &Attrs{}
	check(t, UnionAttrs(ext, none).Flags == 0, "union ext none")
	check(t, UnionAttrs(ext, ext).Flags == AttrExtensionFunctionType, "union ext ext")
	check(t, IntersectAttrs(none, ext).Flags == AttrExtensionFunctionType, "intersect none ext")
	raw := flags(AttrRaw)
	check(t, IntersectAttrs(raw, none).Flags == 0, "intersect raw none")
	check(t, IntersectAttrs(raw, raw).Flags == AttrRaw, "intersect raw raw")
	exact := flags(AttrExact)
	check(t, UnionAttrs(exact, exact).Flags == 0, "union exact")
	check(t, IntersectAttrs(exact, exact).Flags == 0, "intersect exact")
	check(t, AddAttrs(exact, ext).Flags == AttrExact|AttrExtensionFunctionType, "add")
}

// A captured type whose supertype refers back to it (`CAP(out T) <: Inv<CAP>`, as captured
// recursive bounds produce) used to substitute itself without end.
func TestSubstitutionOfSelfReferentialCapturedType(t *testing.T) {
	f := fixture()
	c := f.ctx
	tt, str := tpt(f.t), ty("kotlin/String")
	cc := AllocCapturedConstructor(out(tt), 0, CaptureForSubtyping, 0)
	capT := CapturedType(cc, false)
	cc.InitSupertypes([]TypeId{gen("test/Inv", inv(capT)), list(tt)})
	s := CreateSubstitutorByMap([]ParamSubstitution{{f.t, str}}, false)
	r, ok := s.SubstituteOrNull(c, capT)
	check(t, ok && r.Kind() == KCaptured, "captured type substituted")
	d := r.Data()
	check(t, d.Constructor.Data().Projection == out(str), "projection substituted")
	sup := d.Constructor.Supertypes()
	check(t, len(sup) == 2 && sup[0] == gen("test/Inv", inv(capT)) && sup[1] == list(str), "self-referential supertype kept, others substituted")
}

// The class hierarchy decides e <: R<*>? only where the subtype checker would agree, and never
// for a type alias R: Alias<T> = Pair<String, T> star-projects to Pair<String, *>, which
// Pair<Int, Int> is not a subtype of, while it is of Pair<*, *>.
func TestStarProjectedSubtypeByHierarchy(t *testing.T) {
	f := fixture()
	env := f.ctx.Env.(*MapEnv)
	a, b := tp("A", Out), tp("B", Out)
	env.AddClass(id("kotlin/Pair"), classInfo(KindClass, Final), []TypeParamId{a, b}, []TypeId{ty("kotlin/Any")})
	pt := tp("T", Invariant)
	env.AddAlias(id("test/Alias"), gen("kotlin/Pair", inv(ty("kotlin/String")), inv(TypeParameterType(pt, false))))
	pairIntInt := gen("kotlin/Pair", inv(ty("kotlin/Int")), inv(ty("kotlin/Int")))
	starOf := func(r TypeId) TypeId {
		return ClassType(r.ClassId(), []Projection{{Kind: ProjStar}, {Kind: ProjStar}}, true)
	}
	alias := ClassType(id("test/Alias"), []Projection{inv(ty("kotlin/Int"))}, false)
	if _, decided := StarProjectedSubtypeByHierarchy(f.ctx, pairIntInt, alias); decided {
		t.Error("decided for a type alias receiver")
	}
	if f.sub(pairIntInt, ClassType(id("test/Alias"), []Projection{{Kind: ProjStar}}, true)) {
		t.Error("Pair<Int, Int> <: Alias<*>? (Pair<String, *>?)")
	}
	pair := gen("kotlin/Pair", inv(ty("kotlin/String")), inv(ty("kotlin/String")))
	for _, c := range []struct {
		e, r TypeId
		want bool
	}{
		{pairIntInt, pair, true},
		{ty("kotlin/Int"), ty("kotlin/Number"), true},
		{ty("kotlin/String"), ty("kotlin/Number"), false},
		{ty("kotlin/Nothing"), pair, true},
		{ty("kotlin/String"), ty("kotlin/Any"), true},
		{gen("kotlin/collections/List", inv(ty("kotlin/Int"))), gen("kotlin/collections/Collection", inv(ty("kotlin/String"))), true},
		{alias, pair, true}, // e may be an alias: it is expanded
	} {
		got, decided := StarProjectedSubtypeByHierarchy(f.ctx, c.e, c.r)
		r := c.r
		if len(r.TypeArguments()) == 1 {
			r = ClassType(r.ClassId(), []Projection{{Kind: ProjStar}}, true)
		} else if len(r.TypeArguments()) == 2 {
			r = starOf(r)
		} else {
			r = ClassType(r.ClassId(), nil, true)
		}
		if !decided || got != c.want || got != f.sub(c.e, r) {
			t.Errorf("%v <: %v?: hierarchy %v (decided %v), want %v, checker %v", c.e, r, got, decided, c.want, f.sub(c.e, r))
		}
	}
	// A wrong number of arguments (an erroneous type) is left to the checker, which compares
	// the counts: Pair<*>? and a one-argument Pair are not Pair<*, *>.
	pairOne := gen("kotlin/Pair", inv(ty("kotlin/Int")))
	for _, c := range []struct{ e, r TypeId }{
		{pairIntInt, gen("kotlin/Pair", inv(ty("kotlin/Int")))},
		{pairOne, pair},
		{ty("kotlin/Int"), gen("kotlin/Number", inv(ty("kotlin/Int")))},
	} {
		if got, decided := StarProjectedSubtypeByHierarchy(f.ctx, c.e, c.r); decided {
			stars := make([]Projection, len(c.r.TypeArguments()))
			for i := range stars {
				stars[i] = Projection{Kind: ProjStar}
			}
			t.Errorf("%v <: %v?: decided %v with a mismatched argument count (checker %v)", c.e, c.r, got, f.sub(c.e, ClassType(c.r.ClassId(), stars, true)))
		}
	}
}
