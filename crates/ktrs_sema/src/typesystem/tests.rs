//! Type system tests over a small hand-built class hierarchy.

use std::sync::OnceLock;

use rustc_hash::FxHashMap;
use smallvec::smallvec;

use crate::hir::{ClassKind, Modality, Visibility};
use crate::name::{ClassId, Name};
use crate::symbols::{ClassLikeKind, Status, TypeParamData};
use crate::types::{Args, CaptureStatus, Projection, TypeId, TypeKind, TypeParamId, Variance};

use super::approximator::{ConeTypeApproximator, TypeApproximatorConfiguration as Conf};
use super::checker::{AbstractTypeChecker, TypeCheckerState};
use super::common_supertype::common_super_type;
use super::env::{ClassInfo, LanguageFeature, TypeEnv};
use super::integer_literals;
use super::intersector::intersect_types;
use super::strict_equality::strict_equal_types;
use super::substitution::{ConeSubstitutor, ConeSubstitutorByMap};
use super::supertypes_cache::CorrespondingSupertypesCache;
use super::type_utils::standard_types;
use super::TypeContext;

struct ClassEntry {
    info: ClassInfo,
    params: &'static [TypeParamId],
    supertypes: &'static [TypeId],
}

struct TestEnv {
    classes: FxHashMap<ClassId, ClassEntry>,
    aliases: FxHashMap<ClassId, TypeId>,
    cache: CorrespondingSupertypesCache,
}

impl TypeEnv for TestEnv {
    fn class_info(&self, class: ClassId) -> Option<ClassInfo> {
        self.classes.get(&class).map(|e| e.info).or_else(|| {
            self.aliases.get(&class).map(|_| ClassInfo { like: ClassLikeKind::TypeAlias, status: status(Modality::Final) })
        })
    }
    fn class_type_parameters(&self, class: ClassId) -> &'static [TypeParamId] {
        self.classes.get(&class).map(|e| e.params).unwrap_or(&[])
    }
    fn class_supertypes(&self, class: ClassId) -> Option<&'static [TypeId]> {
        if let Some(e) = self.classes.get(&class) {
            return Some(e.supertypes);
        }
        self.aliases.get(&class).map(|t| &*Box::leak(Box::new([*t])) as &[TypeId])
    }
    fn expand_type_alias(&self, ty: TypeId) -> Option<TypeId> {
        let TypeKind::Class { class, nullable, .. } = ty.kind() else { return None };
        let expansion = *self.aliases.get(class)?;
        Some(if *nullable { expansion.with_marked_nullable(true) } else { expansion })
    }
    fn type_parameter_bounds(&self, param: TypeParamId) -> &'static [TypeId] {
        param.data().bounds.get().map(|b| &b[..]).unwrap_or_else(|| std::slice::from_ref(&standard_types().nullable_any))
    }
    fn supports_feature(&self, _feature: LanguageFeature) -> bool {
        true
    }
    fn corresponding_supertypes_cache(&self) -> &CorrespondingSupertypesCache {
        &self.cache
    }
}

fn status(modality: Modality) -> Status {
    Status { visibility: Visibility::Public, modality, flags: 0 }
}

fn id(s: &str) -> ClassId {
    ClassId::from_string(s)
}

fn tp(name: &str, variance: Variance) -> TypeParamId {
    TypeParamId::alloc(TypeParamData { name: Name::new(name), variance, is_reified: false, owner: OnceLock::new(), bounds: OnceLock::new(), annotations: OnceLock::new() })
}

fn set_bounds(p: TypeParamId, bounds: &[TypeId]) {
    p.data().bounds.set(bounds.into()).expect("bounds set twice");
}

fn ty(c: &str) -> TypeId {
    TypeId::class(id(c), Args::new(), false)
}
fn nty(c: &str) -> TypeId {
    TypeId::class(id(c), Args::new(), true)
}
fn gen(c: &str, args: &[Projection]) -> TypeId {
    TypeId::class(id(c), Args::from(args), false)
}
fn inv(t: TypeId) -> Projection {
    Projection::Invariant(t)
}
fn out(t: TypeId) -> Projection {
    Projection::Out(t)
}
fn in_(t: TypeId) -> Projection {
    Projection::In(t)
}
fn tpt(p: TypeParamId) -> TypeId {
    TypeId::type_parameter(p, false)
}
fn flex(l: TypeId, u: TypeId) -> TypeId {
    TypeId::flexible(l, u)
}

/// Test fixture: the leaked environment and handles to generic parameters.
struct Fx {
    env: &'static TestEnv,
    /// `fun <T> f()`: unbounded type parameter (bound `Any?`).
    t: TypeParamId,
    /// `fun <N : Number> f()`.
    n: TypeParamId,
    /// `interface Bounded<B : CharSequence>`'s parameter.
    bounded_b: TypeParamId,
}

impl Fx {
    fn ctx(&self) -> TypeContext<'static> {
        TypeContext::new(self.env)
    }
    fn sub(&self, a: TypeId, b: TypeId) -> bool {
        let mut state = self.ctx().new_type_checker_state(false, false);
        AbstractTypeChecker::is_subtype_of(&mut state, a, b)
    }
    fn eq(&self, a: TypeId, b: TypeId) -> bool {
        let mut state = self.ctx().new_type_checker_state(false, false);
        AbstractTypeChecker::equal_types(&mut state, a, b)
    }
}

fn fixture() -> Fx {
    let mut classes: FxHashMap<ClassId, ClassEntry> = FxHashMap::default();
    let mut add = |name: &str, kind: ClassKind, modality: Modality, params: Vec<TypeParamId>, supertypes: Vec<TypeId>| {
        classes.insert(
            id(name),
            ClassEntry {
                info: ClassInfo { like: ClassLikeKind::Class(kind), status: status(modality) },
                params: Box::leak(params.into_boxed_slice()),
                supertypes: Box::leak(supertypes.into_boxed_slice()),
            },
        );
    };
    use ClassKind::*;
    use Modality::*;
    let any = ty("kotlin/Any");
    let serializable = ty("java/io/Serializable");
    add("kotlin/Any", Class, Open, vec![], vec![]);
    add("kotlin/Nothing", Class, Final, vec![], vec![any]);
    add("java/io/Serializable", Interface, Abstract, vec![], vec![any]);
    let cmp_t = tp("T", Variance::In);
    add("kotlin/Comparable", Interface, Abstract, vec![cmp_t], vec![any]);
    add("kotlin/Number", Class, Abstract, vec![], vec![any, serializable]);
    add("kotlin/CharSequence", Interface, Abstract, vec![], vec![any]);
    for n in ["Int", "Long", "Short", "Byte"] {
        let name = format!("kotlin/{}", n);
        let s = vec![ty("kotlin/Number"), gen("kotlin/Comparable", &[inv(ty(&name))]), serializable];
        add(&name, Class, Final, vec![], s);
    }
    add(
        "kotlin/String",
        Class,
        Final,
        vec![],
        vec![gen("kotlin/Comparable", &[inv(ty("kotlin/String"))]), ty("kotlin/CharSequence"), serializable],
    );

    let it_t = tp("T", Variance::Out);
    add("kotlin/collections/Iterable", Interface, Abstract, vec![it_t], vec![any]);
    let coll_e = tp("E", Variance::Out);
    add("kotlin/collections/Collection", Interface, Abstract, vec![coll_e], vec![gen("kotlin/collections/Iterable", &[inv(tpt(coll_e))])]);
    let list_e = tp("E", Variance::Out);
    add("kotlin/collections/List", Interface, Abstract, vec![list_e], vec![gen("kotlin/collections/Collection", &[inv(tpt(list_e))])]);
    let mit_t = tp("T", Variance::Invariant);
    add("kotlin/collections/MutableIterable", Interface, Abstract, vec![mit_t], vec![gen("kotlin/collections/Iterable", &[inv(tpt(mit_t))])]);
    let mcoll_e = tp("E", Variance::Invariant);
    add(
        "kotlin/collections/MutableCollection",
        Interface,
        Abstract,
        vec![mcoll_e],
        vec![gen("kotlin/collections/Collection", &[inv(tpt(mcoll_e))]), gen("kotlin/collections/MutableIterable", &[inv(tpt(mcoll_e))])],
    );
    let mlist_e = tp("E", Variance::Invariant);
    add(
        "kotlin/collections/MutableList",
        Interface,
        Abstract,
        vec![mlist_e],
        vec![gen("kotlin/collections/List", &[inv(tpt(mlist_e))]), gen("kotlin/collections/MutableCollection", &[inv(tpt(mlist_e))])],
    );
    let alist_e = tp("E", Variance::Invariant);
    add("test/ArrayList", Class, Open, vec![alist_e], vec![gen("kotlin/collections/MutableList", &[inv(tpt(alist_e))])]);

    // kotlin.Enum<E : Enum<E>> : Comparable<E>
    let enum_e = tp("E", Variance::Invariant);
    set_bounds(enum_e, &[gen("kotlin/Enum", &[inv(tpt(enum_e))])]);
    add("kotlin/Enum", Class, Abstract, vec![enum_e], vec![any, gen("kotlin/Comparable", &[inv(tpt(enum_e))])]);
    add("test/Color", EnumClass, Final, vec![], vec![gen("kotlin/Enum", &[inv(ty("test/Color"))])]);
    add("test/Size", EnumClass, Final, vec![], vec![gen("kotlin/Enum", &[inv(ty("test/Size"))])]);

    // User declarations with variance.
    let inv_t = tp("T", Variance::Invariant);
    add("test/Inv", Interface, Abstract, vec![inv_t], vec![any]);
    let out_t = tp("T", Variance::Out);
    add("test/Out", Interface, Abstract, vec![out_t], vec![any]);
    let in_t = tp("T", Variance::In);
    add("test/In", Interface, Abstract, vec![in_t], vec![any]);
    add("test/Base", Class, Open, vec![], vec![any]);
    add("test/Derived", Class, Final, vec![], vec![ty("test/Base")]);
    add("test/Other", Class, Final, vec![], vec![ty("test/Base")]);
    let bounded_b = tp("B", Variance::Invariant);
    set_bounds(bounded_b, &[ty("kotlin/CharSequence")]);
    add("test/Bounded", Interface, Abstract, vec![bounded_b], vec![any]);
    // class StringList : List<String>
    add("test/StringList", Class, Final, vec![], vec![gen("kotlin/collections/List", &[inv(ty("kotlin/String"))])]);

    let mut aliases = FxHashMap::default();
    aliases.insert(id("test/Str"), ty("kotlin/String"));

    let t = tp("T", Variance::Invariant);
    let n = tp("N", Variance::Invariant);
    set_bounds(n, &[ty("kotlin/Number")]);

    let env: &'static TestEnv = Box::leak(Box::new(TestEnv { classes, aliases, cache: CorrespondingSupertypesCache::new() }));
    Fx { env, t, n, bounded_b }
}

fn list(t: TypeId) -> TypeId {
    gen("kotlin/collections/List", &[inv(t)])
}
fn mlist(t: TypeId) -> TypeId {
    gen("kotlin/collections/MutableList", &[inv(t)])
}

#[test]
fn class_subtyping_and_nullability() {
    let f = fixture();
    let (int, number, any, string, nothing) = (ty("kotlin/Int"), ty("kotlin/Number"), ty("kotlin/Any"), ty("kotlin/String"), ty("kotlin/Nothing"));
    assert!(f.sub(int, number));
    assert!(f.sub(int, any));
    assert!(f.sub(int, nty("kotlin/Any")));
    assert!(!f.sub(int, string));
    assert!(!f.sub(nty("kotlin/Int"), any));
    assert!(f.sub(nty("kotlin/Int"), nty("kotlin/Number")));
    assert!(f.sub(nothing, int));
    assert!(f.sub(nty("kotlin/Nothing"), nty("kotlin/Int")));
    assert!(!f.sub(nty("kotlin/Nothing"), int));
    assert!(f.sub(ty("test/Derived"), ty("test/Base")));
    assert!(!f.sub(ty("test/Base"), ty("test/Derived")));
    assert!(f.sub(string, ty("java/io/Serializable")));
}

#[test]
fn generic_variance() {
    let f = fixture();
    let (int, number, any) = (ty("kotlin/Int"), ty("kotlin/Number"), ty("kotlin/Any"));
    assert!(f.sub(list(int), list(number)));
    assert!(!f.sub(list(number), list(int)));
    assert!(!f.sub(mlist(int), mlist(number)));
    assert!(f.sub(mlist(int), mlist(int)));
    assert!(f.sub(mlist(int), list(number)));
    assert!(f.sub(mlist(int), gen("kotlin/collections/Collection", &[inv(nty("kotlin/Any"))])));
    assert!(f.sub(gen("test/ArrayList", &[inv(int)]), gen("kotlin/collections/Iterable", &[inv(number)])));
    assert!(f.sub(gen("test/In", &[inv(number)]), gen("test/In", &[inv(int)])));
    assert!(!f.sub(gen("test/In", &[inv(int)]), gen("test/In", &[inv(number)])));
    assert!(f.sub(gen("test/Inv", &[inv(int)]), gen("test/Inv", &[out(number)])));
    assert!(!f.sub(gen("test/Inv", &[inv(int)]), gen("test/Inv", &[in_(number)])));
    assert!(f.sub(gen("test/Inv", &[inv(number)]), gen("test/Inv", &[in_(int)])));
    assert!(f.sub(gen("test/Inv", &[inv(int)]), gen("test/Inv", &[Projection::Star])));
    assert!(f.sub(gen("test/Inv", &[out(int)]), gen("test/Inv", &[out(number)])));
    assert!(!f.sub(gen("test/Inv", &[out(number)]), gen("test/Inv", &[inv(number)])));
    // List<*> = List<out Any?>
    assert!(f.sub(gen("kotlin/collections/List", &[Projection::Star]), list(nty("kotlin/Any"))));
    assert!(!f.sub(gen("kotlin/collections/List", &[Projection::Star]), list(any)));
    assert!(f.sub(ty("test/StringList"), list(ty("kotlin/CharSequence"))));
    // Comparable<in T>
    assert!(f.sub(int, gen("kotlin/Comparable", &[inv(int)])));
    assert!(!f.sub(int, gen("kotlin/Comparable", &[inv(number)])));
    assert!(f.sub(int, gen("kotlin/Comparable", &[Projection::Star])));
    assert!(f.sub(ty("test/Color"), gen("kotlin/Comparable", &[inv(ty("test/Color"))])));
    assert!(f.eq(list(int), list(int)));
    assert!(!f.eq(list(int), list(number)));
}

#[test]
fn flexible_types() {
    let f = fixture();
    let c = f.ctx();
    let string = ty("kotlin/String");
    let fs = flex(string, nty("kotlin/String"));
    assert!(f.sub(fs, string));
    assert!(f.sub(nty("kotlin/String"), fs));
    assert!(f.sub(fs, nty("kotlin/CharSequence")));
    assert!(f.eq(fs, string));
    assert!(f.eq(fs, nty("kotlin/String")));
    assert!(!strict_equal_types(c, fs, string));
    assert!(c.is_trivially_flexible(fs));
    assert_eq!(c.with_nullability(fs, true), nty("kotlin/String"));
    assert_eq!(c.with_nullability(fs, false), string);
    // (Mutable)List<String!>
    let int = ty("kotlin/Int");
    let ml = flex(mlist(int), gen("kotlin/collections/List", &[inv(int)]).with_marked_nullable(true));
    assert!(f.sub(ml, list(ty("kotlin/Number"))));
    assert!(f.sub(mlist(int), ml));
    assert!(f.sub(list(int), ml));
    assert!(!c.is_trivially_flexible(ml));
    assert_eq!(c.create_flexible_type(string, string), string);
}

#[test]
fn type_parameters_and_definitely_not_null() {
    let f = fixture();
    let c = f.ctx();
    let t = tpt(f.t);
    let n = tpt(f.n);
    assert!(f.sub(n, ty("kotlin/Number")));
    assert!(f.sub(n, ty("kotlin/Any")));
    assert!(!f.sub(n.with_marked_nullable(true), ty("kotlin/Number")));
    assert!(!f.sub(t, ty("kotlin/Any")));
    assert!(f.sub(t, nty("kotlin/Any")));
    assert!(f.sub(t, t.with_marked_nullable(true)));
    assert!(c.can_be_null(t, true));
    assert!(!c.can_be_null(n, true));

    let dnn = c.make_definitely_not_null_or_not_null(t, false);
    assert!(matches!(dnn.kind(), TypeKind::DefinitelyNotNull { .. }));
    assert!(f.sub(dnn, t));
    assert!(f.sub(dnn, ty("kotlin/Any")));
    assert!(!f.sub(t, dnn));
    assert!(!c.can_be_null(dnn, true));
    assert_eq!(c.with_nullability(dnn, true), t.with_marked_nullable(true));
    // T : Number is already not-null: no DNN.
    assert_eq!(c.make_definitely_not_null_or_not_null(n, false), n);
    // String? & Any = String
    assert_eq!(c.make_definitely_not_null_or_not_null(nty("kotlin/String"), false), ty("kotlin/String"));
    // DNN vs flexible: only with dnnTypesEqualToFlexible
    let tf = flex(t, t.with_marked_nullable(true));
    assert!(!f.sub(tf, dnn));
    let mut state = TypeCheckerState::new(c, false, false, true, super::NoHooks);
    assert!(AbstractTypeChecker::is_subtype_of(&mut state, tf, dnn));
}

#[test]
fn captured_types() {
    let f = fixture();
    let c = f.ctx();
    let (int, number) = (ty("kotlin/Int"), ty("kotlin/Number"));

    // Inv<out Number> captured from expression: Inv<Captured(out Number)>
    let captured_inv = c.capture_from_expression(gen("test/Inv", &[out(number)])).expect("captured");
    let cap = captured_inv.type_arguments()[0].type_or_none().unwrap();
    let cc = c.as_captured_type(cap).expect("captured type");
    assert_eq!(c.capture_status(cc), CaptureStatus::FromExpression);
    // supertypes = intersect(Any?, Number) = [Number]
    assert_eq!(cc.supertypes(), &[number]);
    assert!(f.sub(cap, number));
    assert!(!f.sub(number, cap));
    assert!(f.sub(captured_inv, gen("test/Inv", &[out(number)])));
    assert!(!f.sub(captured_inv, gen("test/Inv", &[inv(number)])));
    assert!(f.sub(captured_inv, gen("test/Inv", &[inv(cap)])));

    // Captured(in Int): Int <: C by the lower type
    let captured_in = c.capture_from_expression(gen("test/Inv", &[in_(int)])).expect("captured");
    let cap_in = captured_in.type_arguments()[0].type_or_none().unwrap();
    assert!(f.sub(int, cap_in));
    assert!(!f.sub(number, cap_in));
    assert!(f.sub(cap_in, nty("kotlin/Any")));
    assert!(!f.sub(cap_in, ty("kotlin/Any")));

    // Captured(*) of Bounded<B : CharSequence> has the parameter bound as supertype
    let captured_star = c.capture_from_expression(gen("test/Bounded", &[Projection::Star])).expect("captured");
    let cap_star = captured_star.type_arguments()[0].type_or_none().unwrap();
    let cs = c.as_captured_type(cap_star).unwrap();
    assert_eq!(cs.supertypes(), &[ty("kotlin/CharSequence")]);
    assert_eq!(c.captured_type_parameter(cs), Some(f.bounded_b));
    assert!(f.sub(cap_star, ty("kotlin/CharSequence")));

    // invariant arguments are not captured
    assert!(c.capture_from_expression(gen("test/Inv", &[inv(int)])).is_none());
    // subtyping a projected type captures for subtyping
    assert!(f.sub(gen("test/Inv", &[out(int)]), gen("test/Inv", &[out(number)])));
}

#[test]
fn self_types_with_star_projections() {
    let f = fixture();
    let color = ty("test/Color");
    let enum_star = gen("kotlin/Enum", &[Projection::Star]);
    assert!(f.sub(color, enum_star));
    assert!(f.sub(color, gen("kotlin/Enum", &[inv(color)])));
    assert!(!f.sub(color, gen("kotlin/Enum", &[inv(ty("test/Size"))])));
    let c = f.ctx();
    let captured = c.capture_from_expression(enum_star).unwrap();
    let cap = captured.type_arguments()[0].type_or_none().unwrap();
    // supertypes: Enum<Captured(*)>
    let s = c.as_captured_type(cap).unwrap().supertypes();
    assert_eq!(s.len(), 1);
    assert_eq!(s[0], gen("kotlin/Enum", &[inv(cap)]));
    assert!(f.sub(cap, enum_star));
}

#[test]
fn intersection_types() {
    let f = fixture();
    let c = f.ctx();
    let (int, number, string, cs) = (ty("kotlin/Int"), ty("kotlin/Number"), ty("kotlin/String"), ty("kotlin/CharSequence"));
    assert_eq!(intersect_types(c, &[int, number], None), int);
    assert_eq!(intersect_types(c, &[cs, string], None), string);
    let cmp_int = gen("kotlin/Comparable", &[inv(int)]);
    let it = intersect_types(c, &[number, cmp_int], None);
    assert!(matches!(it.kind(), TypeKind::Intersection { .. }));
    assert!(f.sub(it, number));
    assert!(f.sub(it, cmp_int));
    assert!(!f.sub(number, it));
    assert!(f.sub(int, it));
    assert!(!f.sub(ty("kotlin/Long"), it));
    // nullability: Number? & Comparable<Int> = Number & Comparable<Int>
    let it2 = intersect_types(c, &[nty("kotlin/Number"), cmp_int], None);
    assert_eq!(it2, it);
    // all nullable: stays nullable
    let it3 = intersect_types(c, &[nty("kotlin/Number"), cmp_int.with_marked_nullable(true)], None);
    assert!(f.sub(nty("kotlin/Int"), it3));
    // flattening (Serializable would be dropped: Number <: Serializable)
    assert_eq!(intersect_types(c, &[it, ty("java/io/Serializable")], None), it);
    let it4 = intersect_types(c, &[it, cs], None);
    match it4.kind() {
        TypeKind::Intersection { types, .. } => assert_eq!(types.len(), 3),
        _ => panic!("{:?}", it4),
    }
    // flexible component: (A..B) & C = (A & C)..(B & C)
    let fs = flex(string, nty("kotlin/String"));
    assert_eq!(intersect_types(c, &[fs, cs], None), string);
}

#[test]
fn integer_literal_types() {
    let f = fixture();
    let c = f.ctx();
    let ilt = integer_literals::create_constant(1, false, |_| true);
    assert!(matches!(ilt.kind(), TypeKind::IntegerLiteral { .. }));
    let (int, long, byte) = (ty("kotlin/Int"), ty("kotlin/Long"), ty("kotlin/Byte"));
    assert!(f.sub(ilt, int));
    assert!(f.sub(ilt, long));
    assert!(f.sub(ilt, byte));
    assert!(f.sub(ilt, ty("kotlin/Number")));
    assert!(f.sub(ilt, gen("kotlin/Comparable", &[Projection::Star])));
    assert!(!f.sub(ilt, ty("kotlin/String")));
    assert!(f.sub(int, ilt));
    assert_eq!(integer_literals::get_approximated_type(ilt, None), int);
    assert_eq!(integer_literals::get_approximated_type(ilt, Some(long)), long);
    assert_eq!(integer_literals::get_approximated_type(ilt, Some(ty("kotlin/String"))), int);
    assert_eq!(integer_literals::create_constant(3_000_000_000, false, |_| true), long);
    let big = integer_literals::create_constant(1000, false, |_| true);
    assert_eq!(c.possible_integer_types(big).as_slice(), &[int, long, ty("kotlin/Short")]);
    assert_eq!(intersect_types(c, &[ilt, long], None), long);
    assert_eq!(c.find_common_integer_literal_types_super_type(&[ilt, long]), Some(long));
    let approximator = ConeTypeApproximator::new(c);
    assert_eq!(approximator.approximate_to_super_type(list(ilt), Conf::FinalApproximationAfterResolutionAndInference), Some(list(int)));
    let expected = Conf::TopLevelIntegerLiteralTypeApproximationWithExpectedType { expected_type_for_integer_literal_type: Some(long) };
    assert_eq!(approximator.approximate_to_super_type(ilt, expected), Some(long));
}

#[test]
fn substitution() {
    let f = fixture();
    let c = f.ctx();
    let t = tpt(f.t);
    let string = ty("kotlin/String");
    let s = ConeSubstitutorByMap::create(smallvec![(f.t, string)], false).unwrap();
    assert_eq!(s.substitute_or_self(c, list(t)), list(string));
    assert_eq!(s.substitute_or_self(c, t.with_marked_nullable(true)), nty("kotlin/String"));
    assert_eq!(s.substitute_or_self(c, gen("test/Inv", &[out(t)])), gen("test/Inv", &[out(string)]));
    assert!(s.substitute_or_null(c, ty("kotlin/Int")).is_none());
    // T & Any with T -> String? = String
    let dnn = c.make_definitely_not_null_or_not_null(t, false);
    let s2 = ConeSubstitutorByMap::create(smallvec![(f.t, nty("kotlin/String"))], false).unwrap();
    assert_eq!(s2.substitute_or_self(c, dnn), string);
    // flexible: T! -> String
    let tf = flex(t, t.with_marked_nullable(true));
    assert_eq!(s.substitute_or_self(c, tf), flex(string, nty("kotlin/String")));
    // identical substitution is Empty
    assert!(ConeSubstitutorByMap::create(smallvec![(f.t, t)], false).is_none());
}

#[test]
fn common_supertypes() {
    let f = fixture();
    let c = f.ctx();
    let (int, long, number, string, any) = (ty("kotlin/Int"), ty("kotlin/Long"), ty("kotlin/Number"), ty("kotlin/String"), ty("kotlin/Any"));
    let serializable = ty("java/io/Serializable");
    assert_eq!(common_super_type(c, &[int, number]), number);
    assert_eq!(common_super_type(c, &[int, nty("kotlin/Number")]), nty("kotlin/Number"));
    assert_eq!(common_super_type(c, &[ty("test/Derived"), ty("test/Other")]), ty("test/Base"));
    assert_eq!(common_super_type(c, &[ty("test/Base"), ty("kotlin/Nothing")]), ty("test/Base"));
    assert_eq!(common_super_type(c, &[ty("test/Derived"), nty("kotlin/Nothing")]), nty("test/Derived"));
    assert_eq!(common_super_type(c, &[list(int), list(string)]), gen("kotlin/collections/List", &[inv(intersect_like(c, &[gen("kotlin/Comparable", &[inv(intersect_like(c, &[int, string]))]), serializable]))]));
    assert_eq!(common_super_type(c, &[mlist(int), mlist(int)]), mlist(int));
    assert_eq!(common_super_type(c, &[mlist(int), mlist(long)]), gen("kotlin/collections/MutableList", &[out(common_super_type(c, &[int, long]))]));

    // CST(Int, String) = Comparable<Int & String> & Serializable
    let cst = common_super_type(c, &[int, string]);
    let TypeKind::Intersection { types, .. } = cst.kind() else { panic!("{:?}", cst) };
    assert_eq!(types.len(), 2);
    assert!(types.contains(&serializable));
    assert!(f.sub(int, cst) && f.sub(string, cst));
    // Approximated for a local declaration: Comparable<*> & java.io.Serializable
    let approximator = ConeTypeApproximator::new(c);
    let approximated = approximator.approximate_to_super_type(cst, Conf::LocalDeclaration).expect("approximated");
    assert_eq!(approximated, intersect_like(c, &[gen("kotlin/Comparable", &[Projection::Star]), serializable]));
    // ... and to their common supertype for a public declaration.
    assert_eq!(approximator.approximate_to_super_type(cst, Conf::SAVE_ANONYMOUS_TYPES), Some(any));

    // CST(Int, Long) = Number & Comparable<Int & Long> & Serializable
    let cst = common_super_type(c, &[int, long]);
    assert!(f.sub(cst, number));
    assert!(f.sub(int, cst) && f.sub(long, cst));
    // flexible: CST(String!, Int) = (Comparable<..> & Serializable)!
    let fs = flex(string, nty("kotlin/String"));
    let r = common_super_type(c, &[fs, int]);
    assert!(c.is_flexible(r));
    // self types: CST(Color, Size) contains Enum<*>
    let r = common_super_type(c, &[ty("test/Color"), ty("test/Size")]);
    assert!(f.sub(r, gen("kotlin/Enum", &[Projection::Star])));
}

fn intersect_like(c: TypeContext<'_>, types: &[TypeId]) -> TypeId {
    intersect_types(c, types, None)
}

#[test]
fn approximation_of_captured_types() {
    let f = fixture();
    let c = f.ctx();
    let approximator = ConeTypeApproximator::new(c);
    let conf = Conf::FinalApproximationAfterResolutionAndInference;
    let (int, number) = (ty("kotlin/Int"), ty("kotlin/Number"));

    let captured = c.capture_from_expression(gen("test/Inv", &[out(number)])).unwrap();
    assert_eq!(approximator.approximate_to_super_type(captured, conf), Some(gen("test/Inv", &[out(number)])));
    let cap = captured.type_arguments()[0].type_or_none().unwrap();
    assert_eq!(approximator.approximate_to_super_type(list(cap), conf), Some(list(number)));
    assert_eq!(approximator.approximate_to_super_type(cap, conf), Some(number));
    assert_eq!(approximator.approximate_to_sub_type(cap, conf), Some(ty("kotlin/Nothing")));

    let captured_in = c.capture_from_expression(gen("test/Inv", &[in_(int)])).unwrap();
    assert_eq!(approximator.approximate_to_super_type(captured_in, conf), Some(gen("test/Inv", &[in_(int)])));

    let captured_star = c.capture_from_expression(gen("test/Bounded", &[Projection::Star])).unwrap();
    assert_eq!(approximator.approximate_to_super_type(captured_star, conf), Some(gen("test/Bounded", &[Projection::Star])));
    // a captured star in another class: List<C> -> List<CharSequence>
    let cap_star = captured_star.type_arguments()[0].type_or_none().unwrap();
    assert_eq!(approximator.approximate_to_super_type(list(cap_star), conf), Some(list(ty("kotlin/CharSequence"))));
    // nullable captured types approximate to nullable bounds
    assert_eq!(approximator.approximate_to_super_type(cap.with_marked_nullable(true), conf), Some(nty("kotlin/Number")));
    // FOR_SUBTYPING captured types are left alone by the final configuration
    let for_subtyping = c.capture_from_arguments(gen("test/Inv", &[out(number)]), CaptureStatus::ForSubtyping).unwrap();
    assert_eq!(approximator.approximate_to_super_type(for_subtyping, conf), None);
    assert_eq!(approximator.approximate_to_super_type(for_subtyping, Conf::SubtypeCapturedTypesApproximation), Some(gen("test/Inv", &[out(number)])));
    // nothing to approximate
    assert_eq!(approximator.approximate_to_super_type(list(int), conf), None);
    // self type: Enum<Captured(*)> approximates to Enum<*>
    let enum_captured = c.capture_from_expression(gen("kotlin/Enum", &[Projection::Star])).unwrap();
    assert_eq!(approximator.approximate_to_super_type(enum_captured, conf), Some(gen("kotlin/Enum", &[Projection::Star])));
}

#[test]
fn type_alias_expansion() {
    let f = fixture();
    let c = f.ctx();
    let s = ty("test/Str");
    assert!(f.sub(s, ty("kotlin/CharSequence")));
    assert!(f.sub(ty("kotlin/String"), s));
    assert!(f.eq(s, ty("kotlin/String")));
    assert!(c.is_marked_nullable(nty("test/Str")));
    assert_eq!(c.type_constructor(s), c.type_constructor(ty("kotlin/String")));
    assert!(!f.sub(nty("test/Str"), ty("kotlin/String")));
}

#[test]
fn error_types() {
    let f = fixture();
    let c = f.ctx();
    let e = c.create_error_type("x", None);
    assert!(!f.sub(e, ty("kotlin/Int")));
    assert!(f.sub(e, e));
    assert!(AbstractTypeChecker::is_subtype_of_ctx(c, e, ty("kotlin/Int"), true));
    assert!(c.can_be_null(e, true));
}
