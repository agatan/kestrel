//! Constraint system tests over an in-memory class hierarchy, with Kotlin 2.3 language
//! settings. Calls are modeled as FIR does: fresh type-parameter-based variables with their
//! declared upper bounds (`CreateFreshTypeVariableSubstitutorStage`), argument / expected type
//! constraints, then `ConstraintSystemCompleter.complete` in FULL mode.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::OnceLock;

use rustc_hash::FxHashMap;
use smallvec::{smallvec, SmallVec};

use ktrs_sema::hir::{ClassKind, Modality, Visibility};
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{ClassLikeKind, Status, TypeParamData};
use ktrs_sema::typesystem::approximator::{ConeTypeApproximator, TypeApproximatorConfiguration as Conf};
use ktrs_sema::typesystem::integer_literals;
use ktrs_sema::typesystem::substitution::{ConeSubstitutor, ConeSubstitutorByMap};
use ktrs_sema::typesystem::supertypes_cache::CorrespondingSupertypesCache;
use ktrs_sema::typesystem::type_utils::standard_types;
use ktrs_sema::typesystem::{ClassInfo, LanguageFeature, LanguageVersion, TypeConstructor, TypeContext, TypeEnv};
use ktrs_sema::types::{Args, CaptureStatus, Projection, TypeId, TypeKind, TypeParamId, TypeVarId, Variance};

use super::completer::{complete, AtomRef, CompletionHost};
use super::completion::ConstraintSystemCompletionMode;
use super::components::{new_type_parameter_based_type_variable, new_type_variable_for_lambda_return_type, InferenceComponents};
use super::dependency_provider::TypeVariableDependencyInformationProvider;
use super::model::constraint::ConstraintKind;
use super::model::position::{ConstraintPosition, ConstraintSystemError, ElementRef};
use super::model::system::NewConstraintSystemImpl;
use super::postponed::{ConePostponedAtomKind, FunctionLikeAtomMarker, PostponedResolvedAtomMarker};

// ------------------------------------------------------------------------------ environment

struct ClassEntry {
    info: ClassInfo,
    params: &'static [TypeParamId],
    supertypes: &'static [TypeId],
}

struct TestEnv {
    classes: FxHashMap<ClassId, ClassEntry>,
    version: LanguageVersion,
    cache: CorrespondingSupertypesCache,
}

impl TypeEnv for TestEnv {
    fn class_info(&self, class: ClassId) -> Option<ClassInfo> {
        self.classes.get(&class).map(|e| e.info)
    }
    fn class_type_parameters(&self, class: ClassId) -> &'static [TypeParamId] {
        self.classes.get(&class).map(|e| e.params).unwrap_or(&[])
    }
    fn class_supertypes(&self, class: ClassId) -> Option<&'static [TypeId]> {
        self.classes.get(&class).map(|e| e.supertypes)
    }
    fn expand_type_alias(&self, _ty: TypeId) -> Option<TypeId> {
        None
    }
    fn type_parameter_bounds(&self, param: TypeParamId) -> &'static [TypeId] {
        param.data().bounds.get().map(|b| &b[..]).unwrap_or_else(|| std::slice::from_ref(&standard_types().nullable_any))
    }
    fn supports_feature(&self, feature: LanguageFeature) -> bool {
        feature.is_enabled_by_default(self.version)
    }
    fn corresponding_supertypes_cache(&self) -> &CorrespondingSupertypesCache {
        &self.cache
    }
}

fn id(s: &str) -> ClassId {
    ClassId::from_string(s)
}
fn tp(name: &str, variance: Variance) -> TypeParamId {
    TypeParamId::alloc(TypeParamData { name: Name::new(name), variance, is_reified: false, owner: OnceLock::new(), bounds: OnceLock::new(), annotations: OnceLock::new() })
}
fn reified_tp(name: &str) -> TypeParamId {
    TypeParamId::alloc(TypeParamData { name: Name::new(name), variance: Variance::Invariant, is_reified: true, owner: OnceLock::new(), bounds: OnceLock::new(), annotations: OnceLock::new() })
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
fn tpt(p: TypeParamId) -> TypeId {
    TypeId::type_parameter(p, false)
}
fn list(t: TypeId) -> TypeId {
    gen("kotlin/collections/List", &[inv(t)])
}
fn invt(t: TypeId) -> TypeId {
    gen("test/Inv", &[inv(t)])
}
fn ilt(value: i64) -> TypeId {
    integer_literals::create_constant(value, false, |_| true)
}
fn int() -> TypeId {
    ty("kotlin/Int")
}
fn string() -> TypeId {
    ty("kotlin/String")
}

fn status(modality: Modality) -> Status {
    Status { visibility: Visibility::Public, modality, flags: 0 }
}

fn env(version: LanguageVersion) -> &'static TestEnv {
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
    add("kotlin/Unit", Object, Final, vec![], vec![any]);
    add("java/io/Serializable", Interface, Abstract, vec![], vec![any]);
    add("kotlin/Comparable", Interface, Abstract, vec![tp("T", Variance::In)], vec![any]);
    add("kotlin/Number", Class, Abstract, vec![], vec![any, serializable]);
    add("kotlin/CharSequence", Interface, Abstract, vec![], vec![any]);
    for n in ["Int", "Long", "Short", "Byte"] {
        let name = format!("kotlin/{}", n);
        let s = vec![ty("kotlin/Number"), gen("kotlin/Comparable", &[inv(ty(&name))]), serializable];
        add(&name, Class, Final, vec![], s);
    }
    add("kotlin/String", Class, Final, vec![], vec![gen("kotlin/Comparable", &[inv(string())]), ty("kotlin/CharSequence"), serializable]);
    let it_t = tp("T", Variance::Out);
    add("kotlin/collections/Iterable", Interface, Abstract, vec![it_t], vec![any]);
    let coll_e = tp("E", Variance::Out);
    add("kotlin/collections/Collection", Interface, Abstract, vec![coll_e], vec![gen("kotlin/collections/Iterable", &[inv(tpt(coll_e))])]);
    let list_e = tp("E", Variance::Out);
    add("kotlin/collections/List", Interface, Abstract, vec![list_e], vec![gen("kotlin/collections/Collection", &[inv(tpt(list_e))])]);
    let fun_r = tp("R", Variance::Out);
    add("kotlin/Function", Interface, Abstract, vec![fun_r], vec![any]);
    let f1_p = tp("P1", Variance::In);
    let f1_r = tp("R", Variance::Out);
    add("kotlin/Function1", Interface, Abstract, vec![f1_p, f1_r], vec![gen("kotlin/Function", &[inv(tpt(f1_r))])]);
    // kotlin.Enum<E : Enum<E>> : Comparable<E>
    let enum_e = tp("E", Variance::Invariant);
    set_bounds(enum_e, &[gen("kotlin/Enum", &[inv(tpt(enum_e))])]);
    add("kotlin/Enum", Class, Abstract, vec![enum_e], vec![any, gen("kotlin/Comparable", &[inv(tpt(enum_e))])]);
    add("test/Inv", Interface, Abstract, vec![tp("T", Variance::Invariant)], vec![any]);
    add("test/Out", Interface, Abstract, vec![tp("T", Variance::Out)], vec![any]);
    add("test/Base", Class, Open, vec![], vec![any]);
    add("test/Derived", Class, Final, vec![], vec![ty("test/Base")]);
    add("test/Other", Class, Final, vec![], vec![ty("test/Base")]);
    Box::leak(Box::new(TestEnv { classes, version, cache: CorrespondingSupertypesCache::new() }))
}

fn components(version: LanguageVersion) -> &'static InferenceComponents<'static> {
    let e: &'static TestEnv = env(version);
    let ctx = TypeContext::new(e);
    let approximator: &'static ConeTypeApproximator<'static> = Box::leak(Box::new(ConeTypeApproximator::new(ctx)));
    Box::leak(Box::new(InferenceComponents::new(ctx, approximator)))
}

fn comps() -> &'static InferenceComponents<'static> {
    components(LanguageVersion::KOTLIN_2_3)
}

// ------------------------------------------------------------------------------ call modeling

/// A candidate call: fresh variables for the callee's type parameters.
struct Call {
    vars: Vec<TypeVarId>,
    substitution: Option<ConeSubstitutorByMap>,
}

impl Call {
    /// `createToFreshVariableSubstitutorAndAddInitialConstraints`.
    fn new(c: &mut NewConstraintSystemImpl<'_>, params: &[TypeParamId]) -> Call {
        let ctx = c.ctx();
        let vars: Vec<TypeVarId> = params.iter().map(|p| new_type_parameter_based_type_variable(*p)).collect();
        let substitution = ConeSubstitutorByMap::create(params.iter().zip(&vars).map(|(p, v)| (*p, ctx.type_variable_default_type(*v))).collect(), false);
        for v in &vars {
            c.register_variable(*v);
        }
        let call = Call { vars, substitution };
        for (p, v) in params.iter().zip(&call.vars) {
            for bound in ctx.get_upper_bounds(*p) {
                let upper = call.subst(c, *bound);
                c.add_subtype_constraint(ctx.type_variable_default_type(*v), upper, ConstraintPosition::DeclaredUpperBound);
            }
        }
        call
    }

    fn subst(&self, c: &NewConstraintSystemImpl<'_>, t: TypeId) -> TypeId {
        match &self.substitution {
            Some(s) => s.substitute_or_self(c.ctx(), t),
            None => t,
        }
    }

    fn argument(&self, c: &mut NewConstraintSystemImpl<'_>, argument_type: TypeId, parameter_type: TypeId, n: u32) {
        let p = self.subst(c, parameter_type);
        c.add_subtype_constraint(argument_type, p, ConstraintPosition::RegularArgument { argument: ElementRef(n) });
    }

    fn expected(&self, c: &mut NewConstraintSystemImpl<'_>, return_type: TypeId, expected_type: TypeId) {
        let r = self.subst(c, return_type);
        c.add_subtype_constraint(r, expected_type, ConstraintPosition::ExpectedType);
    }
}

/// A host without postponed atoms.
struct NoAtoms {
    vars: Vec<TypeVarId>,
}

impl CompletionHost for NoAtoms {
    type StaticReceiverState = ();
    fn ordered_not_analyzed_postponed_arguments(&self) -> Vec<AtomRef> {
        Vec::new()
    }
    fn ordered_type_variables(&self) -> Vec<TypeVarId> {
        self.vars.clone()
    }
    fn find_statement_of_first_atom_with_variable(&self, _type_variable: TypeVarId) -> Option<ElementRef> {
        Some(ElementRef(100))
    }
    fn first_top_level_atom_expression(&self) -> Option<ElementRef> {
        Some(ElementRef(100))
    }
    fn analyze(&mut self, _c: &mut NewConstraintSystemImpl<'_>, _atom: &AtomRef, _with_pcla_session: bool) {
        unreachable!()
    }
    fn analyze_context_sensitive_alternative(&mut self, _c: &mut NewConstraintSystemImpl<'_>, _atom: &AtomRef) {
        unreachable!()
    }
    fn analyze_static_receiver_state(&mut self, _c: &mut NewConstraintSystemImpl<'_>, _state: ()) {
        unreachable!()
    }
    fn find_first_atom_with_expected_type_as_static_receiver_for_fixation(
        &self,
        _c: &NewConstraintSystemImpl<'_>,
        _postponed_arguments: &[AtomRef],
        _dependency_provider: &TypeVariableDependencyInformationProvider,
    ) -> Option<((), bool)> {
        None
    }
    fn transform_to_resolved_lambda(&mut self, _c: &mut NewConstraintSystemImpl<'_>, _atom: &AtomRef, _revised_expected_type: TypeId) {
        unreachable!()
    }
}

fn complete_full(c: &mut NewConstraintSystemImpl<'_>, call: &Call, return_type: TypeId) {
    let r = call.subst(c, return_type);
    let mut host = NoAtoms { vars: call.vars.clone() };
    c.as_constraint_system_completer_context();
    complete(c, ConstraintSystemCompletionMode::Full, r, &mut host, false);
}

fn fixed(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> TypeId {
    *c.fixed_type_variables().get(&v).unwrap_or_else(|| panic!("{} is not fixed", v.data().debug_name.as_str()))
}

/// The result type after the final approximation of completion results.
fn final_type(c: &NewConstraintSystemImpl<'_>, v: TypeVarId) -> TypeId {
    let t = fixed(c, v);
    c.components.approximator.approximate_to_super_type(t, Conf::FinalApproximationAfterResolutionAndInference).unwrap_or(t)
}

fn intersection_components(t: TypeId) -> SmallVec<[TypeId; 2]> {
    match t.kind() {
        TypeKind::Intersection { types, .. } => types.iter().copied().collect(),
        _ => smallvec![t],
    }
}

// ------------------------------------------------------------------------------ tests

/// `fun <T> listOf(vararg elements: T): List<T>`; `listOf(1, "a")` infers
/// `List<Comparable<*> & Serializable>`.
#[test]
fn list_of_int_and_string_is_common_supertype() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    call.argument(&mut c, ilt(1), tpt(t), 0);
    call.argument(&mut c, string(), tpt(t), 1);
    assert!(!c.has_contradiction());
    complete_full(&mut c, &call, list(tpt(t)));
    assert!(!c.has_contradiction(), "{:?}", c.errors());
    let result = fixed(&c, call.vars[0]);
    let components = intersection_components(result);
    let ctx = c.ctx();
    assert_eq!(components.len(), 2, "{:?}", result);
    assert!(components.contains(&ty("java/io/Serializable")), "{:?}", result);
    assert!(components.iter().any(|x| ctx.type_constructor(*x) == TypeConstructor::Class(id("kotlin/Comparable"))), "{:?}", result);
}

/// `listOf(1, 2)`: integer literal types are approximated to `Int`.
#[test]
fn list_of_integer_literals_is_int() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    call.argument(&mut c, ilt(1), tpt(t), 0);
    call.argument(&mut c, ilt(2), tpt(t), 1);
    complete_full(&mut c, &call, list(tpt(t)));
    assert!(!c.has_contradiction());
    assert_eq!(fixed(&c, call.vars[0]), int());
}

/// `val x: List<Long> = listOf(1)`: the integer literal type is fixed to `Long` through the
/// expected type.
#[test]
fn integer_literal_fixed_by_expected_type() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    call.argument(&mut c, ilt(1), tpt(t), 0);
    call.expected(&mut c, list(tpt(t)), list(ty("kotlin/Long")));
    complete_full(&mut c, &call, list(tpt(t)));
    assert!(!c.has_contradiction(), "{:?}", c.errors());
    assert_eq!(fixed(&c, call.vars[0]), ty("kotlin/Long"));
}

/// `val x: List<String> = emptyList()`.
#[test]
fn empty_list_with_expected_type() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    call.expected(&mut c, list(tpt(t)), list(string()));
    complete_full(&mut c, &call, list(tpt(t)));
    assert!(!c.has_contradiction());
    assert_eq!(fixed(&c, call.vars[0]), string());
}

/// `val x = emptyList()`: not enough information.
#[test]
fn empty_list_without_expected_type_reports_not_enough_information() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    complete_full(&mut c, &call, list(tpt(t)));
    assert!(c.has_contradiction());
    let v = call.vars[0];
    assert!(c.errors().iter().any(|e| matches!(&**e,
        ConstraintSystemError::NotEnoughInformationForTypeParameter { type_variable, resolved_atom: ElementRef(100), .. } if *type_variable == v)));
    assert!(c.ctx().is_uninferred_parameter(fixed(&c, v)));
}

/// `fun <T> foo(x: T?): T` with a `String?` argument: `String? <: T?` gives `String <: T`.
#[test]
fn nullable_parameter() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    call.argument(&mut c, nty("kotlin/String"), TypeId::type_parameter(t, true), 0);
    complete_full(&mut c, &call, tpt(t));
    assert!(!c.has_contradiction());
    assert_eq!(fixed(&c, call.vars[0]), string());
}

/// `fun <T> id(x: T): T` with a flexible `String!` argument keeps the flexibility.
#[test]
fn flexible_argument() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    let flexible_string = TypeId::flexible(string(), nty("kotlin/String"));
    call.argument(&mut c, flexible_string, tpt(t), 0);
    complete_full(&mut c, &call, tpt(t));
    assert!(!c.has_contradiction());
    assert_eq!(fixed(&c, call.vars[0]), flexible_string);
}

/// `fun <T> foo(x: Inv<T>)` with a not captured `Inv<out Number>` argument: the checker
/// captures `Captured(out Number)` for subtyping; `T == Captured` becomes `Number <: T` (lower,
/// approximated to the supertype) and `T <: Nothing` (upper, approximated to the subtype).
#[test]
fn captured_type_from_subtyping_is_approximated_in_both_directions() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    call.argument(&mut c, gen("test/Inv", &[out(ty("kotlin/Number"))]), invt(tpt(t)), 0);
    assert!(c.has_contradiction());
    assert!(
        c.errors().iter().any(|e| matches!(&**e,
            ConstraintSystemError::NewConstraintError { lower_type, upper_type, .. } if *lower_type == ty("kotlin/Number") && *upper_type == ty("kotlin/Nothing"))),
        "{:?}",
        c.errors()
    );
}

/// An equality constraint with a captured type for subtyping cannot be approximated.
#[test]
fn captured_type_from_subtyping_in_equality_is_an_error() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    let ctx = c.ctx();
    let number = ty("kotlin/Number");
    let captured = ctx.create_captured_type(out(number), vec![number], None, CaptureStatus::ForSubtyping);
    let tv = ctx.type_variable_default_type(call.vars[0]);
    c.add_equality_constraint(tv, invt(captured), ConstraintPosition::RegularArgument { argument: ElementRef(0) });
    assert!(c.has_contradiction());
    let v = call.vars[0];
    assert!(
        c.errors().iter().any(|e| matches!(&**e, ConstraintSystemError::CapturedTypeFromSubtyping { type_variable, .. } if *type_variable == v)),
        "{:?}",
        c.errors()
    );
}

/// `fun <T> foo(x: Inv<out T>)` with `Inv<out Number>`: `Captured(out Number) <: T` is
/// approximated to `Number <: T`.
#[test]
fn captured_type_from_subtyping_is_approximated_in_lower_constraint() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    call.argument(&mut c, gen("test/Inv", &[out(ty("kotlin/Number"))]), gen("test/Inv", &[out(tpt(t))]), 0);
    complete_full(&mut c, &call, tpt(t));
    assert!(!c.has_contradiction(), "{:?}", c.errors());
    assert_eq!(fixed(&c, call.vars[0]), ty("kotlin/Number"));
}

/// `fun <T : Comparable<T>> maxOf(a: T, b: T): T` with `String` arguments.
#[test]
fn recursive_upper_bound_with_arguments() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    set_bounds(t, &[gen("kotlin/Comparable", &[inv(tpt(t))])]);
    let call = Call::new(&mut c, &[t]);
    call.argument(&mut c, string(), tpt(t), 0);
    call.argument(&mut c, string(), tpt(t), 1);
    complete_full(&mut c, &call, tpt(t));
    assert!(!c.has_contradiction(), "{:?}", c.errors());
    assert_eq!(fixed(&c, call.vars[0]), string());
}

/// `fun <T : Comparable<T>> materialize(): T` without other constraints: `Comparable` has no
/// recursive type parameter, so the bound is not a proper constraint.
#[test]
fn recursive_upper_bound_only_is_not_enough_information() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    set_bounds(t, &[gen("kotlin/Comparable", &[inv(tpt(t))])]);
    let call = Call::new(&mut c, &[t]);
    complete_full(&mut c, &call, tpt(t));
    assert!(c.errors().iter().any(|e| matches!(&**e, ConstraintSystemError::NotEnoughInformationForTypeParameter { .. })));
}

/// `fun <T : Enum<T>> materialize(): T` without other constraints: fixed through the self-type
/// based declared upper bound into a captured type approximated to `Enum<*>`.
#[test]
fn self_type_upper_bound_only() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let enum_t = gen("kotlin/Enum", &[inv(tpt(t))]);
    set_bounds(t, &[enum_t]);
    let call = Call::new(&mut c, &[t]);
    complete_full(&mut c, &call, tpt(t));
    assert!(!c.has_contradiction(), "{:?}", c.errors());
    let result = fixed(&c, call.vars[0]);
    let cc = c.ctx().as_captured_type(result).unwrap_or_else(|| panic!("captured type expected: {:?}", result));
    let enum_star = gen("kotlin/Enum", &[Projection::Star]);
    assert_eq!(cc.data().capture_status, CaptureStatus::FromExpression);
    assert_eq!(cc.supertypes(), &[enum_star]);
    assert_eq!(final_type(&c, call.vars[0]), enum_star);
}

/// `fun <A, B : List<A>> foo(b: B): A` with a `List<String>` argument: `A` is inferred through
/// the incorporation of `List<String> <: B <: List<A>`.
#[test]
fn dependent_variables() {
    let mut c = comps().create_constraint_system();
    let a = tp("A", Variance::Invariant);
    let b = tp("B", Variance::Invariant);
    set_bounds(b, &[list(tpt(a))]);
    let call = Call::new(&mut c, &[a, b]);
    call.argument(&mut c, list(string()), tpt(b), 0);
    complete_full(&mut c, &call, tpt(a));
    assert!(!c.has_contradiction(), "{:?}", c.errors());
    assert_eq!(fixed(&c, call.vars[0]), string());
    assert_eq!(fixed(&c, call.vars[1]), list(string()));
}

/// Fixation order: `fun <K, V : K> foo(v: V, k: K)` with `(Derived, Base)`. `K` has a proper
/// lower constraint; `V <: K` makes `V` depend on `K`.
#[test]
fn fixation_order_with_dependent_variables() {
    let mut c = comps().create_constraint_system();
    let k = tp("K", Variance::Invariant);
    let v = tp("V", Variance::Invariant);
    set_bounds(v, &[tpt(k)]);
    let call = Call::new(&mut c, &[k, v]);
    call.argument(&mut c, ty("test/Derived"), tpt(v), 0);
    call.argument(&mut c, ty("test/Base"), tpt(k), 1);
    let (kv, vv) = (call.vars[0], call.vars[1]);
    let r = call.subst(&c, tpt(k));
    c.as_constraint_system_completer_context();
    // Derived <: V <: K, Base <: K: K is fixed into CST(Derived, Base) = Base first.
    let vars = vec![kv, vv];
    let first = super::fixation_finder::find_first_variable_for_fixation(&c, &vars, &[], ConstraintSystemCompletionMode::Full, r).expect("variable");
    assert!(first.is_ready());
    complete(&mut c, ConstraintSystemCompletionMode::Full, r, &mut NoAtoms { vars }, false);
    assert!(!c.has_contradiction(), "{:?}", c.errors());
    assert_eq!(fixed(&c, kv), ty("test/Base"));
    assert_eq!(fixed(&c, vv), ty("test/Derived"));
    assert_eq!(c.fixed_type_variables().keys().copied().collect::<Vec<_>>(), vec![first.variable, if first.variable == kv { vv } else { kv }]);
}

/// `fun <T> foo(x: T)` with `Nothing` argument: `T := Nothing`.
#[test]
fn nothing_argument() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    call.argument(&mut c, ty("kotlin/Nothing"), tpt(t), 0);
    complete_full(&mut c, &call, tpt(t));
    assert!(!c.has_contradiction());
    assert_eq!(fixed(&c, call.vars[0]), ty("kotlin/Nothing"));
}

/// `inline fun <reified T> foo(x: T): T` with `Nothing` argument and expected type `String`:
/// `Nothing` is not a suitable result for a reified parameter.
#[test]
fn nothing_is_not_suitable_for_reified_parameter() {
    let mut c = comps().create_constraint_system();
    let t = reified_tp("T");
    let call = Call::new(&mut c, &[t]);
    call.argument(&mut c, ty("kotlin/Nothing"), tpt(t), 0);
    call.expected(&mut c, tpt(t), string());
    complete_full(&mut c, &call, tpt(t));
    assert!(!c.has_contradiction());
    assert_eq!(fixed(&c, call.vars[0]), string());
}

/// `fun <T> materialize(): T` with expected type `Unit`.
#[test]
fn unit_expected_type() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    let unit = ty("kotlin/Unit");
    call.expected(&mut c, tpt(t), unit);
    let tv = c.ctx().type_variable_default_type(call.vars[0]);
    assert!(c.has_upper_or_equal_unit_constraint(tv));
    complete_full(&mut c, &call, tpt(t));
    assert_eq!(fixed(&c, call.vars[0]), unit);
}

/// `fun <T : Number> foo(x: T)` with a `String` argument.
#[test]
fn contradiction_with_upper_bound() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    set_bounds(t, &[ty("kotlin/Number")]);
    let call = Call::new(&mut c, &[t]);
    call.argument(&mut c, string(), tpt(t), 7);
    assert!(c.has_contradiction());
    let errors: Vec<_> = c.errors().iter().filter(|e| !e.applicability().is_success()).collect();
    assert_eq!(errors.len(), 1, "{:?}", c.errors());
    match &**errors[0] {
        ConstraintSystemError::NewConstraintError { lower_type, upper_type, position } => {
            assert_eq!(*lower_type, string());
            assert_eq!(*upper_type, ty("kotlin/Number"));
            assert!(matches!(position.from(), ConstraintPosition::RegularArgument { argument: ElementRef(7) }));
        }
        e => panic!("unexpected {:?}", e),
    }
}

/// `fun <T> foo(a: Inv<T>, b: Inv<T>)` with `Inv<Int>` and `Inv<String>`.
#[test]
fn contradicting_equality_constraints() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    call.argument(&mut c, invt(int()), invt(tpt(t)), 0);
    assert!(!c.has_contradiction());
    call.argument(&mut c, invt(string()), invt(tpt(t)), 1);
    assert!(c.has_contradiction());
    assert!(c.errors().iter().any(|e| matches!(&**e, ConstraintSystemError::NewConstraintError { .. })));
}

/// Transactions: a compatibility check leaves the system unchanged.
#[test]
fn compatibility_check_is_rolled_back() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    call.argument(&mut c, string(), tpt(t), 0);
    let tv = c.ctx().type_variable_default_type(call.vars[0]);
    let before = c.not_fixed_type_variables()[&call.vars[0]].raw_constraints_count();
    let initial_before = c.current_storage().initial_constraints.len();
    assert!(!c.is_subtype_constraint_compatible(tv, int()));
    assert!(c.is_subtype_constraint_compatible(tv, ty("kotlin/CharSequence")));
    assert!(!c.has_contradiction());
    assert_eq!(c.not_fixed_type_variables()[&call.vars[0]].raw_constraints_count(), before);
    assert_eq!(c.current_storage().initial_constraints.len(), initial_before);
    assert!(c.add_subtype_constraint_if_compatible(tv, ty("kotlin/CharSequence"), ConstraintPosition::ExpectedType));
    assert!(!c.add_subtype_constraint_if_compatible(tv, int(), ConstraintPosition::ExpectedType));
    assert!(!c.has_contradiction());
}

/// `fun <T : String> materialize(): T` with expected type `Int`: inferred into an empty
/// intersection, reported as a warning in 2.3.
#[test]
fn empty_intersection_from_expected_type() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    set_bounds(t, &[string()]);
    let call = Call::new(&mut c, &[t]);
    call.expected(&mut c, tpt(t), int());
    complete_full(&mut c, &call, tpt(t));
    let result = fixed(&c, call.vars[0]);
    let components = intersection_components(result);
    assert!(components.contains(&string()) && components.contains(&int()), "{:?}", result);
    assert!(c.errors().iter().any(|e| matches!(&**e, ConstraintSystemError::InferredEmptyIntersection { is_error: false, .. })), "{:?}", c.errors());
    assert!(!c.has_contradiction());
}

/// `{Inv<Int> & Inv<String>} <: Inv<T>` creates a fork point; the first successful branch wins.
#[test]
fn fork_point_from_intersection_subtype() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    let ctx = c.ctx();
    let intersection = ctx.intersect_types(&[invt(int()), invt(string())]);
    call.argument(&mut c, intersection, invt(tpt(t)), 0);
    assert_eq!(c.constraints_from_all_fork_points().len(), 1);
    assert!(!c.has_contradiction());
    complete_full(&mut c, &call, tpt(t));
    assert!(c.constraints_from_all_fork_points().is_empty());
    assert!(!c.has_contradiction(), "{:?}", c.errors());
    assert_eq!(fixed(&c, call.vars[0]), int());
}

/// `Foo <: T?` where `T` is contained in an invariant position of the return type and `Foo`
/// is a type parameter with a nullable bound: a fork between `Foo <: T` and `Foo!! <: T`.
#[test]
fn dnn_fork_for_nullable_type_variable() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let foo = tp("Foo", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    call.vars[0].data().contained_in_invariant_or_contravariant_positions.store(true, std::sync::atomic::Ordering::Relaxed);
    call.argument(&mut c, tpt(foo), TypeId::type_parameter(t, true), 0);
    assert_eq!(c.constraints_from_all_fork_points().len(), 1);
    complete_full(&mut c, &call, invt(tpt(t)));
    assert!(!c.has_contradiction(), "{:?}", c.errors());
    // The less conservative `Foo <: T` is preferred.
    assert_eq!(fixed(&c, call.vars[0]), tpt(foo));
}

/// Kotlin 2.0 settings: no fork for `Foo <: T?`, `Foo!! <: T` is concluded directly.
#[test]
fn no_dnn_fork_before_2_1() {
    let mut c = components(LanguageVersion::KOTLIN_2_0).create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let foo = tp("Foo", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    call.argument(&mut c, tpt(foo), TypeId::type_parameter(t, true), 0);
    assert!(c.constraints_from_all_fork_points().is_empty());
    complete_full(&mut c, &call, tpt(t));
    assert_eq!(fixed(&c, call.vars[0]), TypeId::definitely_not_null(tpt(foo)));
}

// ------------------------------------------------------------------------------ postponed atoms

/// A resolved lambda `{ x -> <body of type body_type> }` passed for a `(T) -> R` parameter.
struct FakeLambda {
    expected: TypeId,
    input: TypeId,
    output: TypeId,
    analyzed: Cell<bool>,
}

impl PostponedResolvedAtomMarker for FakeLambda {
    fn expected_type(&self) -> Option<TypeId> {
        Some(self.expected)
    }
    fn analyzed(&self) -> bool {
        self.analyzed.get()
    }
    fn cone_kind(&self) -> ConePostponedAtomKind {
        ConePostponedAtomKind::ResolvedLambda
    }
    fn as_function_like(&self) -> Option<&dyn FunctionLikeAtomMarker> {
        Some(self)
    }
}

impl FunctionLikeAtomMarker for FakeLambda {
    fn input_types(&self) -> Vec<TypeId> {
        vec![self.input]
    }
    fn output_type(&self) -> Option<TypeId> {
        Some(self.output)
    }
}

struct LambdaHost {
    vars: Vec<TypeVarId>,
    lambda: Rc<FakeLambda>,
    body_type: TypeId,
    /// The parameter type seen by the lambda body at analysis.
    analyzed_with: RefCell<Option<TypeId>>,
}

impl CompletionHost for LambdaHost {
    type StaticReceiverState = ();
    fn ordered_not_analyzed_postponed_arguments(&self) -> Vec<AtomRef> {
        if self.lambda.analyzed.get() {
            Vec::new()
        } else {
            vec![self.lambda.clone() as AtomRef]
        }
    }
    fn ordered_type_variables(&self) -> Vec<TypeVarId> {
        self.vars.clone()
    }
    fn find_statement_of_first_atom_with_variable(&self, _type_variable: TypeVarId) -> Option<ElementRef> {
        None
    }
    fn first_top_level_atom_expression(&self) -> Option<ElementRef> {
        Some(ElementRef(0))
    }
    fn analyze(&mut self, c: &mut NewConstraintSystemImpl<'_>, atom: &AtomRef, with_pcla_session: bool) {
        assert!(!with_pcla_session);
        assert_eq!(atom.cone_kind(), ConePostponedAtomKind::ResolvedLambda);
        let parameter_type = c.build_current_substitutor().substitute_or_self(c.ctx(), self.lambda.input);
        *self.analyzed_with.borrow_mut() = Some(parameter_type);
        c.add_subtype_constraint(
            self.body_type,
            self.lambda.output,
            ConstraintPosition::LambdaArgument { anonymous_function: ElementRef(1), return_expression: Some(ElementRef(2)), with_coercion_to_unit: false },
        );
        self.lambda.analyzed.set(true);
    }
    fn analyze_context_sensitive_alternative(&mut self, _c: &mut NewConstraintSystemImpl<'_>, _atom: &AtomRef) {
        unreachable!()
    }
    fn analyze_static_receiver_state(&mut self, _c: &mut NewConstraintSystemImpl<'_>, _state: ()) {
        unreachable!()
    }
    fn find_first_atom_with_expected_type_as_static_receiver_for_fixation(
        &self,
        _c: &NewConstraintSystemImpl<'_>,
        _postponed_arguments: &[AtomRef],
        _dependency_provider: &TypeVariableDependencyInformationProvider,
    ) -> Option<((), bool)> {
        None
    }
    fn transform_to_resolved_lambda(&mut self, _c: &mut NewConstraintSystemImpl<'_>, _atom: &AtomRef, _revised_expected_type: TypeId) {
        unreachable!()
    }
}

/// `fun <T, R> T.let(f: (T) -> R): R` as `"a".let { 1 }`: `T` is fixed before the lambda is
/// analyzed, then `R` from the lambda's return value.
#[test]
fn lambda_input_type_is_fixed_before_analysis() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let r = tp("R", Variance::Invariant);
    let call = Call::new(&mut c, &[t, r]);
    call.argument(&mut c, string(), tpt(t), 0);
    let function_type = gen("kotlin/Function1", &[inv(tpt(t)), inv(tpt(r))]);
    let lambda_return = new_type_variable_for_lambda_return_type("_R");
    let ctx = c.ctx();
    let expected = call.subst(&c, function_type);
    let lambda = Rc::new(FakeLambda {
        expected,
        input: call.subst(&c, tpt(t)),
        output: call.subst(&c, tpt(r)),
        analyzed: Cell::new(false),
    });
    let _ = lambda_return;
    let mut host = LambdaHost { vars: call.vars.clone(), lambda: lambda.clone(), body_type: ilt(1), analyzed_with: RefCell::new(None) };
    let return_type = call.subst(&c, tpt(r));
    c.as_constraint_system_completer_context();
    complete(&mut c, ConstraintSystemCompletionMode::Full, return_type, &mut host, false);
    assert!(!c.has_contradiction(), "{:?}", c.errors());
    assert!(lambda.analyzed.get());
    assert_eq!(*host.analyzed_with.borrow(), Some(string()));
    assert_eq!(fixed(&c, call.vars[0]), string());
    assert_eq!(fixed(&c, call.vars[1]), int());
    assert!(c.not_fixed_type_variables().is_empty());
    let _ = ctx;
}

/// Constraint kinds and simplification: `T <: String` and `String <: T` become `T == String`.
#[test]
fn lower_and_upper_with_same_type_become_equality() {
    let mut c = comps().create_constraint_system();
    let t = tp("T", Variance::Invariant);
    let call = Call::new(&mut c, &[t]);
    let tv = c.ctx().type_variable_default_type(call.vars[0]);
    c.add_subtype_constraint(string(), tv, ConstraintPosition::RegularArgument { argument: ElementRef(0) });
    c.add_subtype_constraint(tv, string(), ConstraintPosition::ExpectedType);
    let constraints = c.not_fixed_type_variables()[&call.vars[0]].constraints_snapshot();
    assert!(constraints.iter().any(|it| it.kind == ConstraintKind::Equality && it.type_ == string()), "{:?}", constraints);
}
