//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirImplementationMismatchChecker.kt and `checkValueParameterNamesWith` of declarationUtils.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; names of the class scope are
//! visited in name order.

use ktrs_sema::hir::{ClassKind, DeclKind, Desugaring, Modality, Source, SrcKind, Visibility};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassSymbol, Origin};
use ktrs_sema::typesystem::checker::TypeCheckerState;
use ktrs_sema::typesystem::substitution::substitutor_by_map;
use ktrs_sema::typesystem::{AbstractTypeChecker, NoHooks};
use ktrs_sema::types::{TypeId, TypeKind, TypeParamId};
use smallvec::SmallVec;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::helpers::source_in_arena;
use crate::checkers::symbol_renderer as sr;
use crate::member_scopes::override_checker::get_non_subsumed_overridden_symbols;
use crate::member_scopes::{self, is_delegated, is_intersection_override, is_substitution_override, MemberWithBaseScope, ScopeRef};

struct Diagnostics {
    reported: Vec<(Source, &'static str, Vec<String>)>,
}

impl Diagnostics {
    /// `reporter.deduplicating()`: one diagnostic per element and factory (the first one).
    fn report(&mut self, source: Source, factory: &'static str, args: Vec<String>) {
        if !self.reported.iter().any(|(s, f, _)| *s == source && *f == factory) {
            self.reported.push((source, factory, args));
        }
    }
}

/// `FirImplementationMismatchChecker.Regular` / `.ForExpectClass`.
pub fn implementation_mismatch_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &d.decl.kind else { return };
    let source = d.decl.source;
    if source.node.is_none() || !(source.kind == SrcKind::Real || source.kind == SrcKind::Desugared(Desugaring::EnumInitializer)) {
        return;
    }
    if matches!(k.class_kind, ClassKind::AnnotationClass | ClassKind::EnumClass) {
        return;
    }
    let Some(class) = d.class() else { return };
    if ctx.r.class_status(class).has(sf::EXPECT) {
        return;
    }
    let Some(phase) = ctx.bodies.phase() else { return };
    if crate::checkers::declaration::overrides::reaches_itself(ctx, class) {
        return;
    }
    let scope = phase.scope_session(ctx.session).unsubstituted_scope(class);
    let mut names: Vec<_> = scope.callable_names().iter().copied().collect();
    names.sort_by_key(|n| n.as_str());
    let mut out = Diagnostics { reported: Vec::new() };
    for name in names {
        member_scopes::prewarm(scope, member_scopes::OverriddenKind::Function, name);
        member_scopes::prewarm(scope, member_scopes::OverriddenKind::Property, name);
        let mut functions = Vec::new();
        scope.process_functions_by_name(name, &mut |f| functions.push(f));
        for f in &functions {
            check_inheritance_clash(ctx, class, source, *f, scope, &mut out);
            check_different_names_for_the_same_parameter(ctx, class, source, *f, scope, &mut out);
        }
        let mut properties = Vec::new();
        scope.process_properties_by_name(name, &mut |p| properties.push(p));
        for p in &properties {
            check_inheritance_clash(ctx, class, source, *p, scope, &mut out);
            check_val_overrides_var(ctx, source, *p, scope, &mut out);
        }
        check_conflicting_members(ctx, d, class, source, &functions, &properties, scope, &mut out);
    }
    for (source, factory, args) in out.reported {
        reporter.report(source, factory, args);
    }
}

fn status(c: CallableSymbol) -> ktrs_sema::symbols::Status {
    member_scopes::status(c)
}

fn is_var(c: CallableSymbol) -> bool {
    c.kind() == CallableKind::Property && status(c).has(sf::IS_VAR)
}

/// `delegatedWrapperData?.containingClass`: the class a delegated member was generated in.
fn delegating_class(c: CallableSymbol) -> Option<ktrs_sema::name::ClassId> {
    is_delegated(c).then(|| c.data().dispatch_class).flatten()
}

/// `substituteTypeParameters(from, to)`.
fn substitute_type_parameters(ctx: &CheckerContext<'_>, t: TypeId, from: CallableSymbol, to: CallableSymbol) -> TypeId {
    let from_params: &[TypeParamId] = &from.data().type_parameters;
    if from_params.is_empty() {
        return t;
    }
    let map: SmallVec<[(TypeParamId, TypeId); 4]> =
        from_params.iter().zip(to.data().type_parameters.iter()).map(|(f, t)| (*f, TypeId::of(TypeKind::TypeParameter { param: *t, nullable: false }))).collect();
    let s = substitutor_by_map(map, false);
    ctx.with_types(|c| s.substitute_or_self(c, t))
}

/// `canOverride`.
fn can_override(ctx: &CheckerContext<'_>, inherited: CallableSymbol, inherited_type: TypeId, base: CallableSymbol, base_type: TypeId) -> bool {
    let substituted = substitute_type_parameters(ctx, inherited_type, inherited, base);
    let dnn_equal_to_flexible =
        member_scopes::ScopeLanguageFeature::AllowDnnTypeOverridingFlexibleType.is_enabled(ctx.language().language_version);
    ctx.with_types(|c| {
        let mut state = TypeCheckerState::new(c, false, false, dnn_equal_to_flexible, NoHooks);
        if is_var(base) {
            AbstractTypeChecker::equal_types(&mut state, substituted, base_type)
        } else {
            AbstractTypeChecker::is_subtype_of(&mut state, substituted, base_type)
        }
    })
}

fn render(ctx: &CheckerContext<'_>, c: CallableSymbol) -> String {
    sr::symbol_with_containing_declaration(ctx.r, ctx.session, Sym::Callable(c))
}

/// `checkInheritanceClash`.
fn check_inheritance_clash(ctx: &CheckerContext<'_>, class: ClassSymbol, source: Source, symbol: CallableSymbol, scope: ScopeRef, out: &mut Diagnostics) {
    let report = |out: &mut Diagnostics, m1: CallableSymbol, m2: CallableSymbol, delegation: bool| {
        let factory = if m1.kind() == CallableKind::Property && m2.kind() == CallableKind::Property {
            if is_var(m1) || is_var(m2) {
                "VAR_TYPE_MISMATCH_ON_INHERITANCE"
            } else if delegation {
                "PROPERTY_TYPE_MISMATCH_BY_DELEGATION"
            } else {
                "PROPERTY_TYPE_MISMATCH_ON_INHERITANCE"
            }
        } else if delegation {
            "RETURN_TYPE_MISMATCH_BY_DELEGATION"
        } else {
            "RETURN_TYPE_MISMATCH_ON_INHERITANCE"
        };
        out.report(source, factory, vec![render(ctx, m1), render(ctx, m2)]);
    };
    // Substitution overrides only materialize a single member.
    if is_substitution_override(symbol) {
        return;
    }
    let intersection_symbols: Vec<CallableSymbol> = if is_delegated(symbol) {
        let all = member_scopes::get_direct_overridden(scope, symbol, false);
        let mut cleared: Vec<CallableSymbol> = match all.iter().find(|s| is_intersection_override(**s)) {
            Some(i) => i.data().intersections.to_vec(),
            None => all,
        };
        cleared.push(symbol);
        cleared
    } else if is_intersection_override(symbol) {
        // `isTrivialIntersectionOverride`.
        let trivial = member_scopes::containing_class_lookup_tag(symbol) != Some(class.class_id()) || member_scopes::override_checker::is_trivial_intersection(MemberWithBaseScope { member: symbol, base_scope: scope });
        if trivial {
            return;
        }
        symbol.data().intersections.to_vec()
    } else {
        return;
    };
    let mut with_types: Vec<(CallableSymbol, TypeId)> = Vec::new();
    for s in &intersection_symbols {
        let Some(t) = s.data().return_type.get().copied() else { return };
        if t.is_error() {
            return;
        }
        with_types.push((*s, t));
    }
    let mut delegation: Option<CallableSymbol> = None;
    let mut implementations = Vec::new();
    for s in &intersection_symbols {
        if delegating_class(*s) == Some(class.class_id()) {
            delegation = Some(*s);
            break;
        }
        if status(*s).modality != Modality::Abstract {
            implementations.push(*s);
        }
    }
    let mut some_clash: Option<(CallableSymbol, CallableSymbol)> = None;
    let compatible = with_types.iter().any(|(m1, t1)| {
        with_types.iter().all(|(m2, t2)| {
            let result = can_override(ctx, *m1, *t1, *m2, *t2);
            if !result && some_clash.is_none() && !can_override(ctx, *m2, *t2, *m1, *t1) {
                some_clash = Some((*m1, *m2));
            }
            result
        })
    });
    if let Some((m1, m2)) = some_clash.filter(|_| !compatible) {
        report(out, m1, m2, false);
        return;
    }
    if delegation.is_some() || !implementations.is_empty() {
        // More than one implementation is reported differently.
        let Some(implementation) = delegation.or_else(|| if implementations.len() == 1 { Some(implementations[0]) } else { None }) else { return };
        let Some(implementation_type) = implementation.data().return_type.get().copied() else { return };
        if let Some((conflict, _)) = with_types.iter().find(|(b, bt)| !can_override(ctx, implementation, implementation_type, *b, *bt)) {
            report(out, implementation, *conflict, delegation.is_some());
        }
    }
}

/// `checkValOverridesVar`.
fn check_val_overrides_var(ctx: &CheckerContext<'_>, source: Source, symbol: CallableSymbol, scope: ScopeRef, out: &mut Diagnostics) {
    if symbol.kind() != CallableKind::Property || is_var(symbol) || !is_delegated(symbol) {
        return;
    }
    let Some(var) = member_scopes::get_direct_overridden(scope, symbol, true).into_iter().find(|o| is_var(*o)) else { return };
    out.report(source, "VAR_OVERRIDDEN_BY_VAL_BY_DELEGATION", vec![render(ctx, symbol), render(ctx, var)]);
}

/// `checkDifferentNamesForTheSameParameterInSupertypes`.
fn check_different_names_for_the_same_parameter(ctx: &CheckerContext<'_>, _class: ClassSymbol, source: Source, function: CallableSymbol, scope: ScopeRef, out: &mut Diagnostics) {
    if function.kind() != CallableKind::Function || !is_intersection_override(function) {
        return;
    }
    let overridden = member_scopes::get_direct_overridden(scope, function, false);
    let stable = |s: CallableSymbol| status(s).has(sf::HAS_STABLE_PARAMETER_NAMES);
    for (i, current) in overridden.iter().enumerate() {
        if !stable(*current) {
            continue;
        }
        for other in &overridden[i + 1..] {
            if !stable(*other) {
                continue;
            }
            let (Some(a), Some(b)) = (current.data().signature.get(), other.data().signature.get()) else { continue };
            let pairs: [(&[ktrs_sema::symbols::ValueParam], &[ktrs_sema::symbols::ValueParam]); 2] = [(&a.value_parameters, &b.value_parameters), (&a.context_parameters, &b.context_parameters)];
            for (xs, ys) in pairs {
                for (index, (x, y)) in xs.iter().zip(ys.iter()).enumerate() {
                    if x.name != y.name {
                        let members = format!("{}, {}", render(ctx, *current), render(ctx, *other));
                        out.report(source, "DIFFERENT_NAMES_FOR_THE_SAME_PARAMETER_IN_SUPERTYPES", vec![x.name.as_str().into(), y.name.as_str().into(), index.to_string(), members]);
                    }
                }
            }
        }
    }
}

/// `isVisibleInClass`: not private, package-private only in the class's package, internal only
/// where the class's module sees the internals of the member's (`canSeeInternalsOf`).
pub(crate) fn is_visible_in_class(ctx: &CheckerContext<'_>, class: ClassSymbol, c: CallableSymbol) -> bool {
    match status(c).visibility {
        Visibility::Private | Visibility::PrivateToThis => false,
        Visibility::PackagePrivate | Visibility::ProtectedAndPackage => member_scopes::containing_class_lookup_tag(c).is_some_and(|o| o.package() == class.class_id().package()),
        Visibility::Internal => match (c.data().origin.session(), class.data().origin.session()) {
            (Some(member), Some(user)) => member == user || ctx.r.session(user).friends.contains(&member),
            _ => false,
        },
        _ => true,
    }
}

/// `checkConflictingMembers`.
#[allow(clippy::too_many_arguments)]
fn check_conflicting_members(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, class: ClassSymbol, source: Source, functions: &[CallableSymbol], properties: &[CallableSymbol], scope: ScopeRef, out: &mut Diagnostics) {
    // `collectCallablesNamed`: intersection overrides of functions stand for their non-subsumed
    // members (of properties: none, as upstream keeps only named functions there).
    let mut all: Vec<CallableSymbol> = Vec::new();
    for f in functions {
        if is_intersection_override(*f) {
            all.extend(get_non_subsumed_overridden_symbols(MemberWithBaseScope { member: *f, base_scope: scope }).into_iter().filter(|s| s.kind() == CallableKind::Function));
        } else {
            all.push(*f);
        }
    }
    for p in properties {
        if !is_intersection_override(*p) {
            all.push(*p);
        }
    }
    all.retain(|c| is_visible_in_class(ctx, class, *c));
    // Group by (context parameter types, receiver type, value parameter types of functions).
    type Key = (Vec<TypeId>, Option<TypeId>, Option<Vec<TypeId>>);
    let key = |c: CallableSymbol| -> Option<Key> {
        let sig = c.data().signature.get()?;
        let values = (c.kind() == CallableKind::Function).then(|| sig.value_parameters.iter().map(|p| p.ty).collect());
        Some((sig.context_parameters.iter().map(|p| p.ty).collect(), sig.receiver, values))
    };
    let mut groups: Vec<(Key, Vec<CallableSymbol>)> = Vec::new();
    for c in all {
        let Some(k) = key(c) else { continue };
        match groups.iter_mut().find(|(g, _)| *g == k) {
            Some((_, members)) => members.push(c),
            None => groups.push((k, vec![c])),
        }
    }
    for (_, members) in groups {
        let Some(clash) = members.windows(2).find(|w| w[0].data().type_parameters.len() != w[1].data().type_parameters.len()) else { continue };
        let first = member_scopes::unwrap_substitution_overrides(clash[0]);
        let second = member_scopes::unwrap_substitution_overrides(clash[1]);
        let first_class = member_scopes::containing_class_lookup_tag(first);
        let second_class = member_scopes::containing_class_lookup_tag(second);
        // Both from one class: CONFLICTING_OVERLOADS was reported there (or K1 compatibility).
        if first_class == second_class {
            continue;
        }
        let this = Some(class.class_id());
        let real_source = |c: CallableSymbol| matches!(c.data().origin, Origin::Source { .. } | Origin::Local { .. }).then(|| source_in_arena(ctx, d.arena, c.data().origin)).flatten().filter(|s| s.kind == SrcKind::Real);
        let rendered = || [clash[0], clash[1]].iter().map(|c| format!("\n{}", sr::symbol(ctx.r, ctx.session, Sym::Callable(*c)))).collect::<String>();
        if let Some(s) = (first_class == this).then(|| real_source(first)).flatten() {
            out.report(s, "CONFLICTING_OVERLOADS", vec![rendered()]);
        } else if let Some(s) = (second_class == this).then(|| real_source(second)).flatten() {
            out.report(s, "CONFLICTING_OVERLOADS", vec![rendered()]);
        } else {
            let members = format!("{}, {}", render(ctx, clash[0]), render(ctx, clash[1]));
            out.report(source, "CONFLICTING_INHERITED_MEMBERS", vec![class.class_id().short_name().as_str().into(), members]);
        }
    }
}
