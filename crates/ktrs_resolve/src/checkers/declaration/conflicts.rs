//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {declaration/FirConflictsDeclarationChecker,FirConflictsHelpers,FirRedeclarationPresenter}.kt and
//! of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/overloads/
//! FirDeclarationOverloadabilityHelperImpl.kt with `signatureComparisonStateIfEquallyOrMoreSpecific`
//! (compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/results/FlatSignature.kt)
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Members are collected from the class declaration (`declaredMemberScope`); inherited members
//! are not considered. Also declaration/FirPackageConflictsWithClassifierChecker.kt and
//! checkers.jvm/.../declaration/FirJvmConflictsChecker.kt.

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_sema::hir::{ClassKind, DeclId, DeclKind, DeclOrigin, Desugaring, ExprKind, SrcKind, Stmt};
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{status_flags, CallableKind, CallableSymbol, ClassSymbol, Origin};
use ktrs_sema::typesystem::substitution::{substitutor_by_map, ConeSubstitutor};
use ktrs_sema::types::{TypeId, TypeKind, TypeParamId};

use crate::checkers::context::{Arena, CheckerContext, DeclNode, ExprNode, Reporter, Sym};
use crate::inference::components::new_type_parameter_based_type_variable;
use crate::inference::model::position::ConstraintPosition;
use crate::providers::SymbolProvider;

/// A declaration taking part in conflict detection.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Conflicting {
    Callable(CallableSymbol),
    Class(ClassSymbol),
    /// A constructor seen through a type alias (`FirDeclarationOrigin.Synthetic.TypeAliasConstructor`):
    /// the alias, then the constructor of its expansion.
    AliasConstructor(ClassSymbol, CallableSymbol),
}

impl Conflicting {
    fn is_function_like(self) -> bool {
        match self {
            Conflicting::Callable(c) => matches!(c.kind(), CallableKind::Function | CallableKind::Constructor),
            Conflicting::AliasConstructor(..) => true,
            Conflicting::Class(_) => false,
        }
    }

    fn callable(self) -> Option<CallableSymbol> {
        match self {
            Conflicting::Callable(c) | Conflicting::AliasConstructor(_, c) => Some(c),
            Conflicting::Class(_) => None,
        }
    }

    fn is_constructor(self) -> bool {
        self.callable().is_some_and(|c| c.kind() == CallableKind::Constructor)
    }

    /// The origin of the declaration the conflict is reported on.
    fn origin(self) -> Origin {
        match self {
            Conflicting::Callable(c) => c.data().origin,
            Conflicting::Class(k) | Conflicting::AliasConstructor(k, _) => k.data().origin,
        }
    }
}

/// `FirRedeclarationPresenter`.
mod presenter {
    use super::*;

    fn callable_prefix(s: &mut String, c: CallableSymbol) {
        s.push('<');
        for _ in 0..c.data().type_parameters.len() {
            s.push(',');
        }
        s.push_str(">[");
        if c.data().signature.get().is_some_and(|sig| sig.receiver.is_some()) {
            s.push(',');
        }
        s.push(']');
    }

    fn callable_id(s: &mut String, c: CallableSymbol) {
        let id = c.data().id;
        s.push_str(&id.package.as_string());
        s.push('/');
        if let Some(class) = id.class {
            s.push_str(&class.relative().as_string());
            s.push('.');
        }
        s.push_str(id.name.as_str());
    }

    fn value_parameters(s: &mut String, c: CallableSymbol) {
        s.push('(');
        if let Some(sig) = c.data().signature.get() {
            for p in &sig.value_parameters {
                if p.vararg_element.is_some() {
                    s.push_str("vararg ");
                }
                s.push(',');
            }
        }
        s.push(')');
    }

    pub fn function(c: CallableSymbol) -> String {
        let mut s = String::new();
        callable_prefix(&mut s, c);
        callable_id(&mut s, c);
        value_parameters(&mut s, c);
        s
    }

    pub fn variable(c: CallableSymbol) -> String {
        let mut s = String::new();
        callable_prefix(&mut s, c);
        callable_id(&mut s, c);
        if c.kind() == CallableKind::Field {
            s.push_str("#f");
        }
        s
    }

    pub fn class_like(id: ClassId) -> String {
        format!("<>[]{}/{}", id.package().as_string(), id.relative().as_string())
    }

    pub fn constructor(c: CallableSymbol, owner: ClassId) -> String {
        let mut s = String::from("<");
        for _ in 0..c.data().type_parameters.len() {
            s.push(',');
        }
        s.push_str(">[]");
        s.push_str(&format!("{}/{}", owner.package().as_string(), owner.relative().as_string()));
        value_parameters(&mut s, c);
        s
    }
}

/// The flat signature of a declaration (`createSignature`).
struct FlatSig {
    type_parameters: Vec<TypeParamId>,
    value_parameter_types: Vec<TypeId>,
    has_extension_receiver: bool,
}

fn flat_signature(c: CallableSymbol, ignore_context_parameters: bool) -> FlatSig {
    let d = c.data();
    let sig = d.signature.get();
    let mut types = Vec::new();
    if let Some(sig) = sig {
        if !ignore_context_parameters {
            types.extend(sig.context_parameters.iter().map(|p| p.ty));
        }
        if let Some(r) = sig.receiver {
            types.push(r);
        }
        if matches!(d.kind, CallableKind::Function | CallableKind::Constructor) {
            types.extend(sig.value_parameters.iter().map(|p| p.ty));
        }
    }
    FlatSig { type_parameters: d.type_parameters.to_vec(), value_parameter_types: types, has_extension_receiver: sig.is_some_and(|s| s.receiver.is_some()) }
}

/// `createSignatureForPossiblyShadowedExtension`: the value parameters of an extension, without
/// its receiver.
fn flat_signature_for_possibly_shadowed_extension(c: CallableSymbol) -> FlatSig {
    let d = c.data();
    let types = match (d.kind, d.signature.get()) {
        (CallableKind::Function, Some(sig)) => sig.value_parameters.iter().map(|p| p.ty).collect(),
        _ => Vec::new(),
    };
    FlatSig { type_parameters: d.type_parameters.to_vec(), value_parameter_types: types, has_extension_receiver: false }
}

/// `signatureComparisonStateIfEquallyOrMoreSpecific` with `OverloadabilitySpecificityCallbacks`: `None` when `specific` is not equally or
/// more specific than `general`; otherwise `then` runs with the comparison state, given as
/// `FlatSignatureComparisonState.isLessSpecific` inside `runTransaction` (the constraints of the
/// comparison stay, those of each call are rolled back).
fn with_comparison_state<R>(
    ctx: &CheckerContext<'_>,
    specific: &FlatSig,
    general: &FlatSig,
    then: impl FnOnce(&mut dyn FnMut(TypeId, TypeId) -> bool) -> R,
) -> Option<R> {
    if specific.has_extension_receiver != general.has_extension_receiver {
        return None;
    }
    if specific.value_parameter_types.len() != general.value_parameter_types.len() {
        return None;
    }
    let Some(phase) = ctx.bodies.phase() else {
        // Without the inference components only non-generic signatures can be compared.
        if !general.type_parameters.is_empty() {
            return None;
        }
        let less = |s: TypeId, g: TypeId| !crate::checkers::helpers::is_subtype_of(ctx, s, g);
        if specific.value_parameter_types.iter().zip(&general.value_parameter_types).any(|(s, g)| less(*s, *g)) {
            return None;
        }
        return Some(then(&mut |s, g| less(s, g)));
    };
    let session = phase.call_session(ctx.session);
    let c = session.ctx;
    let mut cs = session.inference.create_constraint_system();
    let mut map: SmallVec<[(TypeParamId, TypeId); 4]> = SmallVec::new();
    for p in &general.type_parameters {
        let v = new_type_parameter_based_type_variable(*p);
        cs.register_variable(v);
        map.push((*p, TypeId::of(TypeKind::TypeVariable { var: v, nullable: false })));
    }
    let substitutor: Box<dyn ConeSubstitutor> = substitutor_by_map(map.clone(), false);
    for (p, v) in &map {
        for bound in c.get_upper_bounds(*p) {
            cs.add_subtype_constraint(*v, substitutor.substitute_or_self(c, *bound), ConstraintPosition::SimpleConstraintSystem);
        }
    }
    // `isLessSpecific`.
    let is_less_specific = |cs: &mut crate::inference::model::system::NewConstraintSystemImpl<'_>, s: TypeId, g: TypeId| {
        let depends = !general.type_parameters.is_empty()
            && c.contains(g, &mut |t| matches!(t.kind(), TypeKind::TypeParameter { param, .. } if general.type_parameters.contains(&param)));
        if !depends {
            return !c.is_subtype_of_types(s, g, true);
        }
        let substituted = substitutor.substitute_or_self(c, g);
        let prepared = ktrs_sema::typesystem::checker::AbstractTypeChecker::prepare_type(c, s);
        cs.add_subtype_constraint(prepared, substituted, ConstraintPosition::SimpleConstraintSystem);
        cs.has_contradiction()
    };
    for (s, g) in specific.value_parameter_types.iter().zip(&general.value_parameter_types) {
        if is_less_specific(&mut cs, *s, *g) {
            return None;
        }
    }
    Some(then(&mut |s, g| {
        let mut less = false;
        cs.run_transaction(|cs| {
            less = is_less_specific(cs, s, g);
            !less
        });
        less
    }))
}

/// `isShadowingContextParameters(a, b)`: every context parameter type of `a` has an equally or
/// more specific counterpart in `b`, compared in the state of the signature comparison.
fn is_shadowing_context_parameters(a: CallableSymbol, b: CallableSymbol, is_less_specific: &mut dyn FnMut(TypeId, TypeId) -> bool) -> bool {
    let contexts = |c: CallableSymbol| c.data().signature.get().map(|s| s.context_parameters.iter().map(|p| p.ty).collect::<Vec<_>>()).unwrap_or_default();
    let (ca, cb) = (contexts(a), contexts(b));
    ca.iter().all(|ta| cb.iter().any(|tb| !is_less_specific(*tb, *ta)))
}

/// `MAX_COMPLEXITY_FOR_CONTEXT_PARAMETERS`.
const MAX_COMPLEXITY_FOR_CONTEXT_PARAMETERS: usize = 16;

fn context_parameter_count(c: CallableSymbol) -> usize {
    c.data().signature.get().map_or(0, |s| s.context_parameters.len())
}

/// `ConflictState`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ConflictState {
    Conflict,
    /// `b` shadows `a` through context parameters, not the other way.
    ContextParameterShadowing,
    NoConflict,
}

/// `getConflictStateWithContextParameters` (`getContextParameterShadowing(a, b)`: `BothWays`
/// is a conflict, `Shadowing` a shadowing).
fn context_parameter_conflict_state(ctx: &CheckerContext<'_>, a: CallableSymbol, b: CallableSymbol) -> ConflictState {
    let (sa, sb) = (flat_signature(a, true), flat_signature(b, true));
    // Both comparisons are made before the complexity limit, as upstream.
    let (Some(()), Some(())) = (with_comparison_state(ctx, &sa, &sb, |_| ()), with_comparison_state(ctx, &sb, &sa, |_| ())) else {
        return ConflictState::NoConflict;
    };
    if context_parameter_count(a) * context_parameter_count(b) > MAX_COMPLEXITY_FOR_CONTEXT_PARAMETERS {
        return ConflictState::NoConflict;
    }
    let b_shadows_a = with_comparison_state(ctx, &sa, &sb, |less| is_shadowing_context_parameters(b, a, less));
    if b_shadows_a != Some(true) {
        return ConflictState::NoConflict;
    }
    if with_comparison_state(ctx, &sb, &sa, |less| is_shadowing_context_parameters(a, b, less)) == Some(true) {
        ConflictState::Conflict
    } else {
        ConflictState::ContextParameterShadowing
    }
}

/// `isExtensionShadowedByMember` after the value parameter checks: the member's signature
/// without context parameters is as specific as the extension's, and the member's context
/// parameters shadow the extension's.
pub(crate) fn is_extension_shadowed_by_member_signature(ctx: &CheckerContext<'_>, extension: CallableSymbol, member: CallableSymbol) -> bool {
    if context_parameter_count(extension) * context_parameter_count(member) > MAX_COMPLEXITY_FOR_CONTEXT_PARAMETERS {
        return false;
    }
    with_comparison_state(ctx, &flat_signature_for_possibly_shadowed_extension(extension), &flat_signature(member, true), |less| {
        is_shadowing_context_parameters(member, extension, less)
    }) == Some(true)
}

/// `getConflictState` (low-priority annotations and hidden deprecations of source declarations
/// are not known before annotation resolution and are not considered).
fn conflict_state(ctx: &CheckerContext<'_>, a: Conflicting, b: Conflicting) -> ConflictState {
    let low = |x: Conflicting| has_annotation(x, "kotlin/internal/LowPriorityInOverloadResolution");
    if low(a) != low(b) {
        return ConflictState::NoConflict;
    }
    let (Some(a), Some(b)) = (a.callable(), b.callable()) else { return ConflictState::Conflict };
    if are_compatible_main_functions(ctx, a, b) {
        return ConflictState::NoConflict;
    }
    let is_final = |c: CallableSymbol| {
        c.data().status.get().is_some_and(|s| s.modality == ktrs_sema::hir::Modality::Final)
    };
    if is_final(a) && is_final(b) && (is_deprecation_hidden(a) || is_deprecation_hidden(b)) {
        return ConflictState::NoConflict;
    }
    let is_static = |c: CallableSymbol| c.data().status.get().is_some_and(|s| s.has(status_flags::STATIC));
    if a.kind() != CallableKind::EnumEntry && b.kind() != CallableKind::EnumEntry && is_static(a) != is_static(b) {
        return ConflictState::NoConflict;
    }
    context_parameter_conflict_state(ctx, a, b)
}

/// `areCompatibleMainFunctions`: `main` functions of different files do not conflict.
fn are_compatible_main_functions(ctx: &CheckerContext<'_>, a: CallableSymbol, b: CallableSymbol) -> bool {
    let file = |c: CallableSymbol| match c.data().origin {
        Origin::Source { file, .. } => Some(file),
        _ => None,
    };
    file(a) != file(b) && represents_main_function_allowing_conflicting_overloads(ctx, a) && represents_main_function_allowing_conflicting_overloads(ctx, b)
}

/// `representsMainFunctionAllowingConflictingOverloads`.
fn represents_main_function_allowing_conflicting_overloads(ctx: &CheckerContext<'_>, c: CallableSymbol) -> bool {
    let data = c.data();
    if c.kind() != CallableKind::Function || c.name().as_str() != "main" || data.id.class.is_some() {
        return false;
    }
    // `isAllowedForMainFunction`: the default status, except that `suspend` and the
    // return value status may be present.
    let Some(status) = data.status.get() else { return false };
    if status.visibility != ktrs_sema::hir::Visibility::Public && status.modality != ktrs_sema::hir::Modality::Final {
        return false;
    }
    let ignored = status_flags::SUSPEND | status_flags::HAS_STABLE_PARAMETER_NAMES | status_flags::RETURN_VALUE_MUST_USE | status_flags::RETURN_VALUE_IGNORABLE;
    if status.flags & !ignored != 0 {
        return false;
    }
    let Some(sig) = data.signature.get() else { return false };
    if sig.receiver.is_some() || !data.type_parameters.is_empty() || !sig.context_parameters.is_empty() {
        return false;
    }
    let Some(&return_type) = data.return_type.get() else { return false };
    if !ktrs_sema::typesystem::type_utils::is_unit(crate::checkers::helpers::fully_expanded(ctx, return_type)) {
        return false;
    }
    match sig.value_parameters.as_slice() {
        [] => true,
        [p] => {
            // Only `Array<String>` and `Array<out String>`.
            let t = crate::checkers::helpers::fully_expanded(ctx, p.ty);
            if t.class_id() != Some(ktrs_sema::class_id!("kotlin/Array")) {
                return false;
            }
            match t.type_arguments() {
                [ktrs_sema::types::Projection::Invariant(e) | ktrs_sema::types::Projection::Out(e)] => {
                    crate::checkers::helpers::fully_expanded(ctx, *e).class_id() == Some(ktrs_sema::class_id!("kotlin/String")) && !e.is_marked_nullable()
                }
                _ => false,
            }
        }
        _ => false,
    }
}

/// `FirDeclarationCollector.collect`: declarations by representation, with their conflicts.
#[derive(Default)]
struct Collector {
    by_representation: FxHashMap<String, Vec<Conflicting>>,
    conflicts: Vec<(Conflicting, Vec<Conflicting>)>,
    /// `declarationShadowedViaContextParameters`.
    shadowed: Vec<(Conflicting, Vec<Conflicting>)>,
    /// `collectTopLevelConflict` compares each declaration with every other one; class members
    /// are only compared with the ones collected before them (`collectMemberConflict`), and
    /// shadowing is one-way.
    top_level: bool,
}

impl Collector {
    fn conflicts_of(&mut self, d: Conflicting) -> &mut Vec<Conflicting> {
        match self.conflicts.iter().position(|(k, _)| *k == d) {
            Some(i) => &mut self.conflicts[i].1,
            None => {
                self.conflicts.push((d, Vec::new()));
                &mut self.conflicts.last_mut().unwrap().1
            }
        }
    }

    fn collect(&mut self, ctx: &CheckerContext<'_>, d: Conflicting, representation: String) {
        let group = self.by_representation.entry(representation).or_default();
        if group.contains(&d) {
            return;
        }
        group.push(d);
        let others: Vec<Conflicting> = group.iter().copied().filter(|o| *o != d).collect();
        self.conflicts_of(d);
        let mut shadowing = Vec::new();
        for o in others {
            match conflict_state(ctx, d, o) {
                ConflictState::Conflict => {
                    self.conflicts_of(d).push(o);
                    let oc = self.conflicts_of(o);
                    if !oc.contains(&d) {
                        oc.push(d);
                    }
                }
                ConflictState::ContextParameterShadowing => shadowing.push(o),
                ConflictState::NoConflict => {}
            }
            if self.top_level && conflict_state(ctx, o, d) == ConflictState::ContextParameterShadowing {
                match self.shadowed.iter_mut().find(|(k, _)| *k == o) {
                    Some((_, list)) => list.push(d),
                    None => self.shadowed.push((o, vec![d])),
                }
            }
        }
        match self.shadowed.iter_mut().find(|(k, _)| *k == d) {
            Some((_, list)) => list.extend(shadowing),
            None => self.shadowed.push((d, shadowing)),
        }
    }
}

/// `isCollectable` for a declaration of the class / file being checked.
fn is_collectable_decl(arena: Arena<'_>, id: DeclId) -> bool {
    let d = arena.decl(id);
    match &d.kind {
        // You can't redeclare something that has no name (`fun () {}`).
        DeclKind::Function(_) if d.name == ktrs_sema::name::known::NO_NAME_PROVIDED => false,
        DeclKind::Function(_) => d.source.is_real() || d.source.kind == SrcKind::Desugared(Desugaring::DataClassComponentFunction) || d.source.kind == SrcKind::Desugared(Desugaring::DataClassCopyFunction),
        DeclKind::Class(_) | DeclKind::TypeAlias { .. } => !d.name.is_special(),
        DeclKind::Property(_) => {
            !matches!(d.source.kind, SrcKind::Desugared(Desugaring::EnumEntriesProperty)) && d.origin != DeclOrigin::DestructuringDeclarationContainer
        }
        DeclKind::EnumEntry { .. } => true,
        DeclKind::Field { .. } => false,
        _ => false,
    }
}

/// Whether the callable's signature has error types (`isCollectable`).
fn has_error_types(c: CallableSymbol) -> bool {
    let d = c.data();
    // Enum entries have no signature (and nothing that can have an error type).
    let Some(sig) = d.signature.get() else { return c.kind() != CallableKind::EnumEntry };
    sig.context_parameters.iter().chain(&sig.value_parameters).any(|p| ktrs_sema::typesystem::type_utils::has_error(p.ty))
        || sig.receiver.is_some_and(ktrs_sema::typesystem::type_utils::has_error)
}

fn collect_declaration(ctx: &CheckerContext<'_>, c: &mut Collector, arena: Arena<'_>, id: DeclId) {
    if !is_collectable_decl(arena, id) {
        return;
    }
    match ctx.symbol_of(arena, id) {
        Some(Sym::Callable(f)) if f.kind() == CallableKind::Function => {
            if !has_error_types(f) {
                c.collect(ctx, Conflicting::Callable(f), presenter::function(f));
            }
        }
        Some(Sym::Callable(p)) if matches!(p.kind(), CallableKind::Property | CallableKind::EnumEntry | CallableKind::Field) => {
            if !has_error_types(p) {
                c.collect(ctx, Conflicting::Callable(p), presenter::variable(p));
            }
        }
        Some(Sym::Class(k)) => {
            c.collect(ctx, Conflicting::Class(k), presenter::class_like(k.class_id()));
            collect_constructors(ctx, c, k);
        }
        _ => {}
    }
}

/// `collectClassMembers`: the other functions or properties of the class's use-site scope named
/// like the declared `declared` (an enum entry `name` meets `Enum.name`), when collectable and
/// visible in the class. Not ported: the classifiers of the scope.
fn collect_inherited(ctx: &CheckerContext<'_>, c: &mut Collector, class: ClassSymbol, scope: crate::member_scopes::ScopeRef, declared: CallableSymbol) {
    let is_function = match declared.kind() {
        CallableKind::Function => true,
        CallableKind::Property | CallableKind::EnumEntry => false,
        _ => return,
    };
    let mut others: Vec<CallableSymbol> = Vec::new();
    if is_function {
        scope.process_functions_by_name(declared.name(), &mut |o| others.push(o));
    } else {
        scope.process_properties_by_name(declared.name(), &mut |o| others.push(o));
    }
    for o in others {
        if o == declared || has_error_types(o) || !is_collectable_inherited(ctx, o) {
            continue;
        }
        if !crate::checkers::declaration::implementation_mismatch::is_visible_in_class(ctx, class, o) {
            continue;
        }
        let representation = if is_function { presenter::function(o) } else { presenter::variable(o) };
        c.collect(ctx, Conflicting::Callable(o), representation);
    }
}

/// `isCollectable` of a member found in the scope: not hidden to overcome a signature clash,
/// a function not generated with a fake source (data class members aside), a property not
/// generated for an enum class.
fn is_collectable_inherited(ctx: &CheckerContext<'_>, o: CallableSymbol) -> bool {
    let original = crate::member_scopes::unwrap_fake_overrides(o);
    if crate::java::special::is_hidden_to_overcome_signature_clash(original) {
        return false;
    }
    if !matches!(o.kind(), CallableKind::Function | CallableKind::Property | CallableKind::EnumEntry) {
        return false;
    }
    let Origin::Source { file, decl, .. } = original.data().origin else { return true };
    let kind = ctx.r.hir_file(file).decl(decl).source.kind;
    match o.kind() {
        CallableKind::Function => matches!(kind, SrcKind::Real) || matches!(kind, SrcKind::Desugared(Desugaring::DataClassComponentFunction | Desugaring::DataClassCopyFunction)),
        _ => !matches!(kind, SrcKind::Desugared(Desugaring::EnumEntriesProperty)),
    }
}

/// Constructors of a class (not of objects), keyed like functions named after the class.
fn collect_constructors(ctx: &CheckerContext<'_>, c: &mut Collector, k: ClassSymbol) {
    for (ctor, rep) in constructors_of(ctx, k) {
        c.collect(ctx, ctor, rep);
    }
}

/// `expandedClassWithConstructorsScope().processDeclaredConstructors` with their representations:
/// the constructors of a class, or of the class a type alias expands to (none for objects).
fn constructors_of(ctx: &CheckerContext<'_>, k: ClassSymbol) -> Vec<(Conflicting, String)> {
    let is_alias = k.data().like == ktrs_sema::symbols::ClassLikeKind::TypeAlias;
    let class = if is_alias { ctx.r.alias_expansion(k).and_then(|t| t.class_id()).and_then(|id| ctx.r.class_like(ctx.session, id)) } else { Some(k) };
    let Some(class) = class.filter(|x| !matches!(ctx.r.class_kind(*x), Some(ClassKind::Object | ClassKind::EnumEntry))) else { return Vec::new() };
    let Some(members) = class.data().members.get() else { return Vec::new() };
    members
        .constructors
        .iter()
        .filter(|ctor| !has_error_types(**ctor))
        .map(|ctor| {
            let conflicting = if is_alias { Conflicting::AliasConstructor(k, *ctor) } else { Conflicting::Callable(*ctor) };
            (conflicting, presenter::constructor(*ctor, k.class_id()))
        })
        .collect()
}

/// The source of a declaration of this file (top-level, member or, in `arena`, local).
fn source_of(ctx: &CheckerContext<'_>, arena: Arena<'_>, d: Conflicting) -> Option<ktrs_sema::hir::Source> {
    match d.origin() {
        Origin::Source { file, decl, .. } if file == ctx.file.id => Some(ctx.file.decl(decl).source),
        Origin::Local { file, body, decl, .. } if file == ctx.file.id && arena.body_id() == Some(body) => Some(arena.decl(decl).source),
        _ => None,
    }
}

/// `reportConflicts`. `container`: the source of the class whose members are checked.
fn report(ctx: &CheckerContext<'_>, arena: Arena<'_>, c: Collector, container_is_file: bool, container: Option<ktrs_sema::hir::Source>, reporter: &mut Reporter<'_>) {
    for (d, symbols) in c.conflicts {
        if symbols.is_empty() {
            continue;
        }
        let source = match d {
            Conflicting::Class(k) => source_of_class(ctx, k),
            // A substitution or intersection override of the class's scope: the container.
            Conflicting::Callable(f) if crate::member_scopes::unwrap_fake_overrides(f) != f => container,
            // `Synthetic.TypeAliasConstructor`: the type alias.
            Conflicting::Callable(_) | Conflicting::AliasConstructor(..) => source_of(ctx, arena, d),
        };
        let Some(source) = source else { continue };
        // Generated members of a data class (`Synthetic.DataClassMember`): the container.
        let generated = matches!(source.kind, SrcKind::Desugared(Desugaring::DataClassComponentFunction | Desugaring::DataClassCopyFunction));
        let Some(source) = (if generated { container } else { Some(source) }) else { continue };
        let is_primary = |x: Conflicting| match x {
            Conflicting::Callable(f) => is_primary_constructor(ctx, f),
            Conflicting::AliasConstructor(..) => true,
            Conflicting::Class(_) => false,
        };
        if is_primary(d) && symbols.iter().all(|s| is_primary(*s)) {
            continue;
        }
        // `isExpectAndNonExpect`: an `expect` declaration and its `actual` in one module.
        if let [single] = symbols[..] {
            if is_expect(ctx, d) != is_expect(ctx, single) {
                reporter.report(source, "EXPECT_AND_ACTUAL_IN_THE_SAME_MODULE", vec![declaration_name(d)]);
                continue;
            }
        }
        let factory = if d.is_function_like() {
            "CONFLICTING_OVERLOADS"
        } else if matches!(d, Conflicting::Class(_)) && container_is_file && symbols.iter().any(|s| matches!(s, Conflicting::Class(_))) {
            "CLASSIFIER_REDECLARATION"
        } else {
            "REDECLARATION"
        };
        // `SYMBOLS_ON_NEXT_LINES`.
        let rendered: String = symbols.iter().map(|s| format!("\n{}", render(ctx, *s))).collect();
        reporter.report(source, factory, vec![rendered]);
    }
    for (d, symbols) in c.shadowed {
        if symbols.is_empty() {
            continue;
        }
        let Some(source) = source_of(ctx, arena, d) else { continue };
        let rendered: String = symbols.iter().map(|s| format!("\n{}", render(ctx, *s))).collect();
        reporter.report(source, "CONTEXTUAL_OVERLOAD_SHADOWED", vec![rendered]);
    }
}

fn is_primary_constructor(ctx: &CheckerContext<'_>, f: CallableSymbol) -> bool {
    if f.kind() != CallableKind::Constructor {
        return false;
    }
    match f.data().origin {
        Origin::Source { file, decl, .. } if file == ctx.file.id => matches!(&ctx.file.decl(decl).kind, DeclKind::Constructor(c) if c.is_primary),
        _ => false,
    }
}

fn source_of_class(ctx: &CheckerContext<'_>, k: ClassSymbol) -> Option<ktrs_sema::hir::Source> {
    match k.data().origin {
        Origin::Source { file, decl, .. } if file == ctx.file.id => Some(ctx.file.decl(decl).source),
        _ => None,
    }
}

/// `FirDiagnosticRenderers.SYMBOL`.
/// `resolvedStatus?.isExpect == true`.
fn is_expect(ctx: &CheckerContext<'_>, s: Conflicting) -> bool {
    match s {
        Conflicting::Class(k) => ctx.r.class_status(k).has(status_flags::EXPECT),
        Conflicting::Callable(c) | Conflicting::AliasConstructor(_, c) => c.data().status.get().is_some_and(|st| st.has(status_flags::EXPECT)),
    }
}

/// `DECLARATION_NAME` of a conflicting declaration.
fn declaration_name(s: Conflicting) -> String {
    match s {
        Conflicting::Class(k) => k.class_id().short_name().as_str().to_string(),
        Conflicting::Callable(c) | Conflicting::AliasConstructor(_, c) => c.name().as_str().to_string(),
    }
}

fn render(ctx: &CheckerContext<'_>, s: Conflicting) -> String {
    let sym = match s {
        Conflicting::Callable(c) | Conflicting::AliasConstructor(_, c) => crate::checkers::context::Sym::Callable(c),
        Conflicting::Class(k) => crate::checkers::context::Sym::Class(k),
    };
    crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, sym)
}

/// `FirConflictsDeclarationChecker` for a file: top-level declarations against the package
/// members of the module (`collectTopLevel`).
pub fn conflicts_file_checker(ctx: &CheckerContext<'_>, reporter: &mut Reporter<'_>) {
    let file = ctx.file;
    let arena = Arena::File(file);
    let mut c = Collector { top_level: true, ..Collector::default() };
    let mut names: Vec<Name> = Vec::new();
    for &d in &file.declarations {
        collect_declaration(ctx, &mut c, arena, d);
        let n = file.decl(d).name;
        if !names.contains(&n) {
            names.push(n);
        }
    }
    // Declarations of other files of the module with the same names.
    let sources = &ctx.r.session(ctx.session).sources;
    for name in names {
        let mut others = crate::providers::Callables::new();
        sources.top_level_callables(file.package, name, &mut others);
        for o in others {
            let Origin::Source { file: f, .. } = o.data().origin else { continue };
            if f == file.id || has_error_types(o) || is_private(o) {
                continue;
            }
            let rep = match o.kind() {
                CallableKind::Function => presenter::function(o),
                _ => presenter::variable(o),
            };
            // Only conflicts of this file's declarations are reported.
            if c.by_representation.contains_key(&rep) {
                c.collect(ctx, Conflicting::Callable(o), rep);
            }
        }
        // Classifier sources: the classifier the package scope finds, and the other ones of the
        // same class id (`nameConflictsTracker`).
        let class_id = ClassId::top_level(file.package, name);
        let mut classifiers: Vec<ClassSymbol> = sources.class_like(class_id).into_iter().collect();
        for k in sources.classifier_redeclarations(class_id) {
            if !classifiers.contains(k) {
                classifiers.push(*k);
            }
        }
        for k in classifiers {
            if matches!(k.data().origin, Origin::Source { file: f, .. } if f == file.id) {
                continue;
            }
            let rep = presenter::class_like(class_id);
            if c.by_representation.contains_key(&rep) {
                c.collect(ctx, Conflicting::Class(k), rep);
            }
            // Its constructors against the named functions of this file.
            for (ctor, rep) in constructors_of(ctx, k) {
                if c.by_representation.contains_key(&rep) {
                    c.collect(ctx, ctor, rep);
                }
            }
        }
    }
    // Keep the conflicts of this file's declarations.
    c.conflicts.retain(|(d, _)| matches!(d.origin(), Origin::Source { file: x, .. } if x == file.id));
    c.shadowed.retain(|(d, _)| matches!(d.origin(), Origin::Source { file: x, .. } if x == file.id));
    // `collectTopLevel` collects constructors against named functions only; constructors of one
    // top-level class conflict with each other in `collectClassMembers` (`context.isTopLevel`).
    for (d, symbols) in &mut c.conflicts {
        if d.is_constructor() {
            symbols.retain(|s| !s.is_constructor());
        }
        // `collectTopLevelConflict`: a callable that is not visible from the file (outside of
        // every class) is no conflict: a private or protected constructor.
        symbols.retain(|s| !(s.is_constructor() && s.callable().is_some_and(is_visible_in_its_class_only)));
    }
    report(ctx, arena, c, true, None, reporter);
}

fn is_visible_in_its_class_only(c: CallableSymbol) -> bool {
    use ktrs_sema::hir::Visibility as V;
    c.data().status.get().is_some_and(|s| matches!(s.visibility, V::Private | V::PrivateToThis | V::Protected))
}

/// Private top-level callables of other files are not visible (`visibilityChecker.isVisible`).
fn is_private(c: CallableSymbol) -> bool {
    c.data().status.get().is_some_and(|s| s.visibility == ktrs_sema::hir::Visibility::Private)
}

/// `FirConflictsDeclarationChecker` for a class (`collectClassMembers`).
pub fn conflicts_class_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(class) | DeclKind::AnonymousObject(class)) = &d.decl.kind else { return };
    let mut c = Collector::default();
    if ctx.containing_declarations.is_empty() {
        if let Some(k) = d.class() {
            collect_constructors(ctx, &mut c, k);
        }
    }
    let scope = d.class().and_then(|k| ctx.bodies.phase().map(|p| (k, p.scope_session(ctx.session).unsubstituted_scope(k))));
    for &m in &class.declarations {
        collect_declaration(ctx, &mut c, d.arena, m);
        if let (Some((k, scope)), Some(Sym::Callable(declared))) = (scope, ctx.symbol_of(d.arena, m)) {
            if is_collectable_decl(d.arena, m) {
                collect_inherited(ctx, &mut c, k, scope, declared);
            }
        }
    }
    report(ctx, d.arena, c, false, Some(d.decl.source), reporter);
}

/// `FirConflictsExpressionChecker`: `checkForLocalRedeclarations` over the variables and
/// classes declared in a block, and `checkForLocalConflictingFunctions` (local functions and
/// the constructors of local classes declared in the same block).
pub fn conflicts_block_checker(ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::Block { statements } = &e.expr.kind else { return };
    let arena = e.arena;
    // `isDestructuredParameter`: those are checked with the parameters of their lambda.
    if !is_destructured_parameters_block(arena, statements) {
        let declared: Vec<DeclId> = statements
            .iter()
            .filter_map(|s| match s {
                Stmt::Decl(id) if matches!(arena.decl(*id).kind, DeclKind::Property(_) | DeclKind::Class(_) | DeclKind::TypeAlias { .. }) => Some(*id),
                _ => None,
            })
            .collect();
        report_local_redeclarations(ctx, arena, declared, reporter);
    }
    let mut c = Collector::default();
    for s in statements {
        let Stmt::Decl(id) = s else { continue };
        let decl = arena.decl(*id);
        match (&decl.kind, ctx.symbol_of(arena, *id)) {
            (DeclKind::Function(_), Some(Sym::Callable(f))) if f.kind() == CallableKind::Function && is_collectable_decl(arena, *id) => {
                if !has_error_types(f) {
                    c.collect(ctx, Conflicting::Callable(f), presenter::function(f));
                }
            }
            (DeclKind::Class(_), Some(Sym::Class(k))) => collect_constructors(ctx, &mut c, k),
            _ => {}
        }
    }
    c.conflicts.retain(|(d, _)| d.is_function_like());
    report(ctx, arena, c, false, None, reporter);
}

/// The block the raw builder puts around a lambda body with destructured parameters: the
/// component variables (`getDestructuredParameter() != null`), then the body block itself.
fn is_destructured_parameters_block(arena: Arena<'_>, statements: &[Stmt]) -> bool {
    matches!(statements.last(), Some(Stmt::Expr(body)) if arena.expr(*body).source.kind == SrcKind::Desugared(Desugaring::LambdaDestructuringBlock))
}

/// `checkForLocalRedeclarations` for type parameters and value parameters of a declaration
/// (`getDestructuredParameters`: with the variables of destructured lambda parameters).
pub fn local_redeclarations_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    if !d.decl.source.is_real() {
        return;
    }
    let mut groups: Vec<Vec<DeclId>> = Vec::new();
    match &d.decl.kind {
        DeclKind::Class(c) => groups.push(c.type_parameters.clone()),
        DeclKind::Function(f) => {
            groups.push(f.type_parameters.to_vec());
            groups.push(f.context_parameters.iter().chain(&f.value_parameters).copied().collect());
        }
        DeclKind::Property(p) => {
            groups.push(p.type_parameters.to_vec());
            if let Some(s) = p.setter.filter(|s| d.arena.decl(*s).source.is_real()) {
                if let DeclKind::PropertyAccessor(a) = &d.arena.decl(s).kind {
                    groups.push(p.context_parameters.iter().chain(&a.value_parameters).copied().collect());
                }
            }
        }
        DeclKind::Constructor(c) => groups.push(c.context_parameters.iter().chain(&c.value_parameters).copied().collect()),
        DeclKind::AnonymousFunction(f) => {
            let mut parameters: Vec<DeclId> = f.context_parameters.iter().chain(&f.value_parameters).copied().collect();
            if let Some(ExprKind::Block { statements }) = f.body.map(|code| &d.arena.expr(code.root).kind) {
                if is_destructured_parameters_block(d.arena, statements) {
                    parameters.extend(statements.iter().filter_map(|s| match s {
                        Stmt::Decl(id) => Some(*id),
                        _ => None,
                    }));
                }
            }
            groups.push(f.type_parameters.to_vec());
            groups.push(parameters);
        }
        DeclKind::TypeAlias { type_parameters, .. } => groups.push(type_parameters.clone()),
        _ => {}
    }
    for g in groups {
        report_local_redeclarations(ctx, d.arena, g, reporter);
    }
}

/// `checkForLocalRedeclarations`: REDECLARATION on every one of the declarations of a scope
/// that share a name.
fn report_local_redeclarations(ctx: &CheckerContext<'_>, arena: Arena<'_>, declarations: Vec<DeclId>, reporter: &mut Reporter<'_>) {
    if declarations.len() <= 1 {
        return;
    }
    let mut by_name: Vec<(Name, Vec<DeclId>)> = Vec::new();
    for id in declarations {
        let decl = arena.decl(id);
        if decl.name.is_special() {
            continue;
        }
        match by_name.iter_mut().find(|(n, _)| *n == decl.name) {
            Some((_, v)) => v.push(id),
            None => by_name.push((decl.name, vec![id])),
        }
    }
    for (_, ids) in by_name {
        if ids.len() > 1 {
            // `SYMBOLS_ON_NEXT_LINES` of all the same-named declarations.
            let rendered: String = ids
                .iter()
                .map(|id| match ctx.symbol_of(arena, *id) {
                    Some(sym) => format!("\n{}", crate::checkers::symbol_renderer::symbol(ctx.r, ctx.session, sym)),
                    None => format!("\n{}", arena.decl(*id).name.as_str()),
                })
                .collect();
            for id in &ids {
                reporter.report(arena.decl(*id).source, "REDECLARATION", vec![rendered.clone()]);
            }
        }
    }
}

fn annotations_of(x: Conflicting) -> &'static [ktrs_sema::symbols::AnnotationValue] {
    let a = match x {
        Conflicting::Callable(c) | Conflicting::AliasConstructor(_, c) => c.data().annotations.get(),
        Conflicting::Class(k) => k.data().annotations.get(),
    };
    a.map(|a| &a[..]).unwrap_or(&[])
}

fn has_annotation(x: Conflicting, id: &str) -> bool {
    let id = ClassId::from_string(id);
    annotations_of(x).iter().any(|a| a.class_id == id)
}

/// `isDeprecationLevelHidden`: `@Deprecated(level = DeprecationLevel.HIDDEN)`. Local
/// declarations never get a resolved `deprecationsProvider` (it is computed for non-local
/// declarations in COMPILER_REQUIRED_ANNOTATIONS), so they are never hidden here.
fn is_deprecation_hidden(c: CallableSymbol) -> bool {
    if matches!(c.data().origin, Origin::Local { .. }) {
        return false;
    }
    let ids = ktrs_sema::standard::standard_class_ids();
    annotations_of(Conflicting::Callable(c)).iter().any(|a| {
        a.class_id == ids.annotations.deprecated
            && a.arguments.iter().any(|(n, v)| n.as_str() == "level" && matches!(v, ktrs_sema::symbols::ConstValue::Enum(_, e) if e.as_str() == "HIDDEN"))
    })
}

/// `FirPackageConflictsWithClassifierChecker`: a source classifier of this module named like
/// the package of the file or one of its parents.
pub fn package_conflicts_with_classifier_checker(ctx: &CheckerContext<'_>, reporter: &mut Reporter<'_>) {
    let mut package = Some(ctx.file.package);
    while let Some(current) = package {
        let Some(parent) = current.parent() else { break };
        package = Some(parent);
        let name = current.short_name();
        let class_id = ClassId::top_level(parent, name);
        let Some(symbol) = ctx.r.class_like(ctx.session, class_id) else { continue };
        if !matches!(symbol.data().origin, Origin::Source { session, .. } if session == ctx.session) {
            continue;
        }
        reporter.report(ctx.file.package_source, "PACKAGE_CONFLICTS_WITH_CLASSIFIER", vec![class_id.as_fq_name().as_string()]);
    }
}

/// `FirJvmConflictsChecker`: a class also declared in the Java sources of the module.
pub fn jvm_conflicts_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    // A type alias only when it is `actual`.
    let DeclKind::Class(_) = &d.decl.kind else { return };
    let Some(class) = d.class() else { return };
    if class.class_id().is_local() || ctx.r.class_status(class).has(status_flags::EXPECT) {
        return;
    }
    let Some(java) = ctx.r.session(ctx.session).providers.java_sources.as_ref().and_then(|p| p.class_like(class.class_id())) else { return };
    let rendered: String = [class, java].iter().map(|s| format!("\n{}", render(ctx, Conflicting::Class(*s)))).collect();
    reporter.report(d.decl.source, "CLASSIFIER_REDECLARATION", vec![rendered]);
}
