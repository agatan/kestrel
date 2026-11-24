//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/{FirOverrideChecker,OverrideCheckerUtils}.kt, compiler/fir/checkers/checkers.common/
//! src/org/jetbrains/kotlin/fir/analysis/FirOverridesBackwardCompatibilityHelper.kt and its JVM
//! part (checkers.jvm .../FirJvmOverridesBackwardCompatibilityHelper.kt) from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust. Only the members declared in the class (sources
//! and generated data class members) are checked; deprecation and opt-in propagation checks are
//! not ported yet.

use ktrs_sema::hir::{ClassKind, DeclKind, Desugaring, Modality, SrcKind, Visibility};
use ktrs_sema::symbols::{status_flags, CallableKind, CallableSymbol, Origin, Status, SyntheticKind};
use ktrs_sema::typesystem::checker::TypeCheckerState;
use ktrs_sema::typesystem::substitution::substitutor_by_map;
use ktrs_sema::typesystem::{AbstractTypeChecker, NoHooks};
use ktrs_sema::types::{TypeId, TypeKind, TypeParamId};
use smallvec::SmallVec;

use crate::checkers::symbol_renderer as sr;
use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::java::class_map::java_to_kotlin_class_map;
use crate::member_scopes::{self, get_direct_overridden_safe, ScopeRef};

fn status(c: CallableSymbol) -> Status {
    member_scopes::status(c)
}

/// `Visibilities.compare`: `first.compareTo(second)`, else `-second.compareTo(first)`; `None`
/// when incomparable (`internal` vs `protected`).
fn compare_visibility(a: Visibility, b: Visibility) -> Option<i32> {
    compare_to(a, b).or_else(|| compare_to(b, a).map(|r| -r))
}

/// `Visibility.compareTo`: `Visibilities.compareLocal` over `ORDERED_VISIBILITIES` for Kotlin
/// visibilities; Java `PackageVisibility` and `ProtectedAndPackage` are below every visibility
/// but private (and `ProtectedAndPackage` incomparable to `internal`).
fn compare_to(a: Visibility, b: Visibility) -> Option<i32> {
    let is_private = |v: Visibility| matches!(v, Visibility::Private | Visibility::PrivateToThis);
    match a {
        Visibility::PackagePrivate => Some(if a == b { 0 } else if is_private(b) { 1 } else { -1 }),
        Visibility::ProtectedAndPackage => match b {
            _ if a == b => Some(0),
            Visibility::Internal => None,
            _ => Some(if is_private(b) { 1 } else { -1 }),
        },
        _ => {
            if a == b {
                return Some(0);
            }
            let ordered = |v: Visibility| match v {
                Visibility::PrivateToThis | Visibility::Private => Some(0),
                Visibility::Internal | Visibility::Protected => Some(1),
                Visibility::Public => Some(2),
                _ => None,
            };
            let (x, y) = (ordered(a)?, ordered(b)?);
            (x != y).then_some(x - y)
        }
    }
}

/// `KtDiagnosticRenderers.VISIBILITY`.
fn visibility_text(v: Visibility) -> &'static str {
    crate::checkers::renderers::visibility(v)
}

/// The `NOTHING_TO_OVERRIDE` candidates (`reportNothingToOverride`): open or abstract members of
/// the same name and kind declared in supertypes, rendered as
/// ` Potential signatures for overriding:` + `SYMBOLS_ON_NEXT_LINES`.
fn nothing_to_override_candidates(ctx: &CheckerContext<'_>, member: CallableSymbol, scope: ScopeRef) -> String {
    let own = member_scopes::containing_class_lookup_tag(member);
    let mut candidates = Vec::new();
    let mut collect = |c: CallableSymbol| {
        let open = matches!(status(c).modality, Modality::Open | Modality::Abstract);
        if open && member_scopes::containing_class_lookup_tag(member_scopes::unwrap_fake_overrides(c)) != own {
            candidates.push(c);
        }
    };
    if member.kind() == CallableKind::Property {
        scope.process_properties_by_name(member.name(), &mut collect);
    } else {
        scope.process_functions_by_name(member.name(), &mut collect);
    }
    if candidates.is_empty() {
        return String::new();
    }
    let symbols: String = candidates.iter().map(|c| format!("\n{}", sr::callable(ctx.r, ctx.session, *c))).collect();
    format!(" Potential signatures for overriding:{symbols}")
}

/// `FirOverrideChecker` (`Regular` and `ForExpectClass`).
pub fn override_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(class) | DeclKind::AnonymousObject(class)) = &d.decl.kind else { return };
    let Some(class_symbol) = d.class() else { return };
    let Some(phase) = ctx.bodies.phase() else { return };
    // Don't report override problems with bad supertypes.
    if class_symbol.data().supertypes.get().is_some_and(|s| s.iter().any(|t| t.is_error())) {
        return;
    }
    let has_callables = class.declarations.iter().any(|m| matches!(d.arena.decl(*m).kind, DeclKind::Function(_) | DeclKind::Property(_)));
    // Intersection overrides are only created in the scope of a class with several supertypes.
    let may_have_intersections = class_symbol.data().supertypes.get().is_some_and(|s| s.len() > 1);
    // Member scopes of a class reachable from its own supertypes (a loop through another
    // module, `classpathSubstitution/cyclicSupertype.kt`) are not built.
    if !(has_callables || may_have_intersections) || reaches_itself(ctx, class_symbol) {
        return;
    }
    let scope_session = phase.scope_session(ctx.session);
    let scope = scope_session.unsubstituted_scope(class_symbol);
    if may_have_intersections {
        check_intersection_overrides(class_symbol, d.decl.source, scope, reporter);
    }
    for &m in &class.declarations {
        let decl = d.arena.decl(m);
        let Some(Sym::Callable(member)) = ctx.symbol_of(d.arena, m) else { continue };
        if !matches!(member.kind(), CallableKind::Function | CallableKind::Property) {
            continue;
        }
        let checked = decl.source.is_real()
            || matches!(decl.source.kind, SrcKind::Desugared(Desugaring::PropertyFromParameter | Desugaring::DataClassComponentFunction | Desugaring::DataClassCopyFunction));
        if !checked {
            continue;
        }
        check_member(ctx, d.arena, member, decl, d.decl, class_symbol, scope, scope_session, reporter);
    }
}

/// `visibilityChecker.isVisible(overridden, ..., dispatchReceiver = null,
/// skipCheckForContainingClassVisibility = true)` from a member of the subclass: protected members
/// are visible there, internal ones in the same or a friend module, Java package-private ones in
/// the same package.
fn is_visible_from_subclass(ctx: &CheckerContext<'_>, member: CallableSymbol, overridden: CallableSymbol) -> bool {
    match status(overridden).visibility {
        Visibility::Private | Visibility::PrivateToThis => false,
        Visibility::Internal => match overridden.data().origin.session() {
            Some(s) => s == ctx.session || ctx.r.session(ctx.session).friends.contains(&s),
            None => false,
        },
        Visibility::PackagePrivate => Some(overridden.data().id.package) == member.data().dispatch_class.map(|c| c.package()),
        _ => true,
    }
}

fn check_member(
    ctx: &CheckerContext<'_>,
    arena: crate::checkers::context::Arena<'_>,
    member: CallableSymbol,
    decl: &ktrs_sema::hir::Decl,
    class_decl: &ktrs_sema::hir::Decl,
    class_symbol: ktrs_sema::symbols::ClassSymbol,
    scope: ScopeRef,
    scope_session: &'static member_scopes::ScopeSession,
    reporter: &mut Reporter<'_>,
) {
    let overridden = get_direct_overridden_safe(scope, member);
    let source = decl.source;
    let class_source = class_decl.source;
    let st = status(member);
    // `checkSuspend`.
    let is_suspend = |c: CallableSymbol| status(c).has(status_flags::SUSPEND);
    if let Some(mismatch) = overridden.iter().copied().find(|o| is_suspend(*o) != is_suspend(member)) {
        if overridden.iter().any(|o| is_suspend(*o) != is_suspend(mismatch)) {
            // `(DECLARATION_NAME(containing class), commaSeparated(SYMBOL_WITH_CONTAINING_DECLARATION))`.
            let class = member.data().dispatch_class.map(|c| c.short_name().as_str().to_string()).unwrap_or_default();
            let members = overridden.iter().map(|o| sr::symbol_with_containing_declaration(ctx.r, ctx.session, Sym::Callable(*o))).collect::<Vec<_>>().join(", ");
            reporter.report(source, "CONFLICTING_INHERITED_MEMBERS", vec![class, members]);
        } else {
            let name = if is_suspend(member) { "NON_SUSPEND_OVERRIDDEN_BY_SUSPEND" } else { "SUSPEND_OVERRIDDEN_BY_NON_SUSPEND" };
            reporter.report(source, name, vec![member.name().as_str().into(), sr::symbol_with_containing_declaration(ctx.r, ctx.session, Sym::Callable(mismatch))]);
        }
    }
    // `checkDataClassMembers`: the generated members of a data class, reported on the class.
    if matches!(decl.source.kind, SrcKind::Desugared(Desugaring::DataClassComponentFunction | Desugaring::DataClassCopyFunction)) {
        let conflicting = overridden.iter().copied().find(|o| status(*o).modality == Modality::Final).or_else(|| return_type_conflict(ctx, member, &overridden));
        if let Some(conflicting) = conflicting {
            reporter.report(
                class_source,
                "DATA_CLASS_OVERRIDE_CONFLICT",
                vec![sr::callable(ctx.r, ctx.session, member), sr::symbol_with_containing_declaration(ctx.r, ctx.session, Sym::Callable(conflicting))],
            );
        }
        // `checkDataClassCopy`.
        if member.name().as_str() == "copy" {
            if let Some(owner) = overridden.first().and_then(|o| member_scopes::containing_class_lookup_tag(*o)) {
                reporter.report(class_source, "DATA_CLASS_OVERRIDE_DEFAULT_VALUES", vec![member.name().as_str().into(), owner.short_name().as_str().into()]);
            }
        }
        return;
    }
    if !st.has(status_flags::OVERRIDE) {
        if overridden.is_empty() || override_can_be_omitted(ctx, &overridden, scope_session) {
            return;
        }
        let Some(o) = overridden.iter().map(|o| member_scopes::original_or_self(*o)).find(|o| is_visible_from_subclass(ctx, member, *o)) else { return };
        let Some(owner) = member_scopes::containing_class_lookup_tag(o) else { return };
        reporter.report(source, "VIRTUAL_MEMBER_HIDDEN", vec![member.name().as_str().into(), owner.short_name().as_str().into()]);
        return;
    }
    if overridden.is_empty() {
        reporter.report(source, "NOTHING_TO_OVERRIDE", vec![member.name().as_str().into(), nothing_to_override_candidates(ctx, member, scope)]);
        return;
    }
    crate::checkers::expression::opt_in::check_overridden_experimentalities(ctx, arena, member, decl, class_decl, class_symbol, &overridden, reporter);
    if let Some(f) = overridden.iter().find(|o| status(**o).modality == Modality::Final) {
        if let Some(owner) = member_scopes::containing_class_lookup_tag(*f) {
            reporter.report(source, "OVERRIDING_FINAL_MEMBER", vec![f.name().as_str().into(), owner.short_name().as_str().into()]);
        }
    }
    if member.kind() == CallableKind::Property {
        let is_var = |c: CallableSymbol| status(c).has(status_flags::IS_VAR);
        if !is_var(member) {
            if let Some(v) = overridden.iter().find(|o| o.kind() == CallableKind::Property && is_var(**o)) {
                reporter.report(source, "VAR_OVERRIDDEN_BY_VAL", vec![sr::symbol_with_containing_declaration(ctx.r, ctx.session, Sym::Callable(*v)), sr::callable(ctx.r, ctx.session, member)]);
            }
            if !st.has(status_flags::LATEINIT) {
                if let Some(v) = overridden.iter().find(|o| o.kind() == CallableKind::Property && status(**o).has(status_flags::LATEINIT) && !is_var(**o)) {
                    reporter.report(source, "LATEINIT_VAL_OVERRIDDEN_BY_VAL", vec![v.name().as_str().into(), member.name().as_str().into()]);
                }
            }
        }
    }
    check_visibility_of_member(arena, member, decl, st.visibility, &overridden, reporter);
    check_deprecation(ctx, scope, member, &overridden, source, reporter);
    // `checkDefaultValues`.
    if member.kind() == CallableKind::Function {
        if let DeclKind::Function(f) = &decl.kind {
            for &p in &f.value_parameters {
                if let DeclKind::ValueParameter(vp) = &arena.decl(p).kind {
                    if let Some(dv) = vp.default_value {
                        if let Some(root) = crate::checkers::expression::type_mismatch::code_root(ctx, arena, dv) {
                            reporter.report(root.expr.source, "DEFAULT_VALUE_NOT_ALLOWED_IN_OVERRIDE", vec![]);
                        }
                    }
                }
            }
        }
    }
    // `OverrideCheckerUtils.checkReturnType`.
    let Some(own_return) = member.data().return_type.get().copied() else { return };
    if own_return.is_error() {
        return;
    }
    for o in &overridden {
        let Some(base_return) = o.data().return_type.get().copied() else { continue };
        let base_return = substitute_all_type_parameters(ctx, base_return, member, *o);
        let is_var = o.kind() == CallableKind::Property && status(*o).has(status_flags::IS_VAR);
        // `dnnTypesEqualToFlexible = LanguageFeature.AllowDnnTypeOverridingFlexibleType.isEnabled()`:
        // `Inv<E & Any>` may override a Java `Inv<E!>`.
        let dnn_equal_to_flexible =
            member_scopes::ScopeLanguageFeature::AllowDnnTypeOverridingFlexibleType.is_enabled(ctx.language().language_version);
        let ok = ctx.with_types(|c| {
            let mut state = TypeCheckerState::new(c, false, false, dnn_equal_to_flexible, NoHooks);
            if is_var {
                AbstractTypeChecker::equal_types(&mut state, own_return, base_return)
            } else {
                AbstractTypeChecker::is_subtype_of(&mut state, own_return, base_return)
            }
        });
        if !ok {
            let name = match member.kind() {
                CallableKind::Function => "RETURN_TYPE_MISMATCH_ON_OVERRIDE",
                _ if status(member).has(status_flags::IS_VAR) => "VAR_TYPE_MISMATCH_ON_OVERRIDE",
                _ => "PROPERTY_TYPE_MISMATCH_ON_OVERRIDE",
            };
            reporter.report(source, name, vec![sr::callable(ctx.r, ctx.session, member), sr::symbol_with_containing_declaration(ctx.r, ctx.session, Sym::Callable(*o))]);
            return;
        }
    }
}

/// `OverrideCheckerUtils.checkReturnType`: the first overridden member whose return type the
/// member's is not compatible with.
fn return_type_conflict(ctx: &CheckerContext<'_>, member: CallableSymbol, overridden: &[CallableSymbol]) -> Option<CallableSymbol> {
    let own_return = member.data().return_type.get().copied().filter(|t| !t.is_error())?;
    overridden.iter().copied().find(|o| {
        let Some(base_return) = o.data().return_type.get().copied() else { return false };
        let base_return = substitute_all_type_parameters(ctx, base_return, member, *o);
        let is_var = o.kind() == CallableKind::Property && status(*o).has(status_flags::IS_VAR);
        let dnn_equal_to_flexible = member_scopes::ScopeLanguageFeature::AllowDnnTypeOverridingFlexibleType.is_enabled(ctx.language().language_version);
        !ctx.with_types(|c| {
            let mut state = TypeCheckerState::new(c, false, false, dnn_equal_to_flexible, NoHooks);
            if is_var {
                AbstractTypeChecker::equal_types(&mut state, own_return, base_return)
            } else {
                AbstractTypeChecker::is_subtype_of(&mut state, own_return, base_return)
            }
        })
    })
}

/// `checkMember` of the intersection overrides the class's own scope creates
/// (`processAllProperties` / `processAllFunctions` members with origin `IntersectionOverride`
/// whose containing class is this one); their source is the class. Only the visibility checks
/// apply to them: modality, return types and deprecation are skipped for intersection overrides,
/// and their `var`-ness is the one of a `var` they intersect.
fn check_intersection_overrides(class_symbol: ktrs_sema::symbols::ClassSymbol, source: ktrs_sema::hir::Source, scope: ScopeRef, reporter: &mut Reporter<'_>) {
    let class_id = class_symbol.class_id();
    let is_own = |c: CallableSymbol| {
        matches!(c.data().origin, Origin::Synthetic { kind: SyntheticKind::IntersectionOverride, .. }) && member_scopes::containing_class_lookup_tag(c) == Some(class_id)
    };
    let mut members = Vec::new();
    for &name in scope.callable_names() {
        scope.process_properties_by_name(name, &mut |c| {
            if is_own(c) {
                members.push(c);
            }
        });
        scope.process_functions_by_name(name, &mut |c| {
            if is_own(c) {
                members.push(c);
            }
        });
    }
    for member in members {
        // `ensureKnownVisibility` before `checkVisibility`'s other checks.
        if !ensure_known_visibility(status(member).visibility, member.name().as_str(), source, false, reporter) {
            continue;
        }
        let overridden = get_direct_overridden_safe(scope, member);
        if overridden.is_empty() {
            continue;
        }
        let accessors = (member.kind() == CallableKind::Property).then(|| member.data().accessors.get().copied()).flatten();
        let Some(accessors) = accessors.filter(|a| a.getter.is_some() || a.setter.is_some()) else {
            let pairs: Vec<_> = overridden.iter().map(|o| (*o, *o)).collect();
            check_visibility(status(member).visibility, &pairs, source, false, reporter);
            continue;
        };
        let overridden_accessors = |o: &CallableSymbol| if o.kind() == CallableKind::Property { o.data().accessors.get().copied() } else { None };
        // `wouldMissDiagnosticInK1`: an accessor of an intersection override whose visibility
        // differs from the property's is reported as a warning.
        let differs = |a: CallableSymbol| status(a).visibility != status(member).visibility;
        if let Some(getter) = accessors.getter {
            let pairs: Vec<_> = overridden.iter().map(|o| (overridden_accessors(o).and_then(|a| a.getter).unwrap_or(*o), *o)).collect();
            if ensure_known_visibility(status(getter).visibility, "accessor", source, differs(getter), reporter) {
                check_visibility(status(getter).visibility, &pairs, source, differs(getter), reporter);
            }
        }
        if let Some(setter) = accessors.setter {
            let pairs: Vec<_> = overridden.iter().filter_map(|o| overridden_accessors(o).and_then(|a| a.setter).map(|s| (s, *o))).collect();
            if ensure_known_visibility(status(setter).visibility, "accessor", source, differs(setter), reporter) {
                check_visibility(status(setter).visibility, &pairs, source, differs(setter), reporter);
            }
        }
    }
}

/// `checkDeprecation`: an override of only deprecated members must be deprecated itself, and so
/// must an override of a JDK member Kotlin hides in its declaring class (KT-65440).
/// `getDeprecation(...)` of a callable as `all ?: bySpecificSite.values.firstOrNull()`: a property
/// without its own deprecation takes that of its getter, then of its setter
/// (`@Deprecated("") get`).
fn deprecation_with_accessors(ctx: &CheckerContext<'_>, c: CallableSymbol) -> Option<crate::checkers::expression::deprecation::Deprecation> {
    use crate::checkers::expression::deprecation::callable_deprecation;
    callable_deprecation(ctx, c).or_else(|| {
        if !matches!(c.kind(), CallableKind::Property | CallableKind::SyntheticProperty) {
            return None;
        }
        let accessors = member_scopes::unwrap_fake_overrides(c).data().accessors.get().copied()?;
        accessors.getter.and_then(|g| callable_deprecation(ctx, g)).or_else(|| accessors.setter.and_then(|s| callable_deprecation(ctx, s)))
    })
}

fn check_deprecation(ctx: &CheckerContext<'_>, scope: ScopeRef, member: CallableSymbol, overridden: &[CallableSymbol], source: ktrs_sema::hir::Source, reporter: &mut Reporter<'_>) {
    if deprecation_with_accessors(ctx, member).is_some() {
        return;
    }
    if !overridden.is_empty() && overridden.iter().all(|o| deprecation_with_accessors(ctx, *o).is_some()) {
        let o = overridden[0];
        let message = deprecation_with_accessors(ctx, o).and_then(|d| d.message).unwrap_or_default();
        reporter.report(source, "OVERRIDE_DEPRECATION", vec![o.name().as_str().into(), message]);
        return;
    }
    // `FirDeprecationChecker.DeprecatedOverrideOfHiddenReplacements`.
    let replacement = match member.name().as_str() {
        "getFirst" => Some("first()"),
        "getLast" => Some("last()"),
        "toArray" => None,
        _ => return,
    };
    if member.kind() != CallableKind::Function {
        return;
    }
    use crate::java::mapped::{hidden_status_of_call, CallToPotentiallyHiddenSymbolResult as R};
    let mut hidden_overridden = None;
    member_scopes::process_all_overridden(scope, member_scopes::OverriddenKind::Function, member, &mut |o| {
        if hidden_status_of_call(o, false, true) == R::VisibleWithDeprecation {
            hidden_overridden = Some(o);
            member_scopes::ProcessorAction::Stop
        } else {
            member_scopes::ProcessorAction::Next
        }
    });
    let Some(o) = hidden_overridden else { return };
    // `getDeprecatedOverrideOfHiddenMessage`.
    let message = match replacement {
        Some(r) => format!("This declaration will be renamed in a future version of Kotlin. Please consider using the '{r}' stdlib extension if the collection supports fast random access."),
        None => "This declaration is redundant in Kotlin and might be removed soon.".to_owned(),
    };
    reporter.report(source, "OVERRIDE_DEPRECATION", vec![o.name().as_str().into(), message]);
}

/// `checkVisibility` of a declared member: a property with accessors delegates the check to
/// them (`canDelegateVisibilityConsistencyChecksToAccessors`), so that `private set` of an
/// override of a public `var` is reported on the setter.
fn check_visibility_of_member(
    arena: crate::checkers::context::Arena<'_>,
    member: CallableSymbol,
    decl: &ktrs_sema::hir::Decl,
    visibility: Visibility,
    overridden: &[CallableSymbol],
    reporter: &mut Reporter<'_>,
) {
    let accessors = (member.kind() == CallableKind::Property).then(|| member.data().accessors.get().copied()).flatten();
    let Some(accessors) = accessors.filter(|a| a.getter.is_some() || a.setter.is_some()) else {
        let pairs: Vec<_> = overridden.iter().map(|o| (*o, *o)).collect();
        check_visibility(visibility, &pairs, decl.source, false, reporter);
        return;
    };
    if overridden.is_empty() {
        return;
    }
    let DeclKind::Property(p) = &decl.kind else { panic!("property symbol without a property declaration") };
    // An accessor without its own declaration (`val x = 1`) has the property's source
    // (`KtFakeSourceElementKind.DefaultAccessor`).
    let accessor_source = |d: Option<ktrs_sema::hir::DeclId>| d.map(|d| arena.decl(d).source).filter(|s| s.is_real()).unwrap_or(decl.source);
    let overridden_accessors = |o: &CallableSymbol| if o.kind() == CallableKind::Property || o.kind() == CallableKind::SyntheticProperty { o.data().accessors.get().copied() } else { None };
    if let Some(getter) = accessors.getter {
        let overridden_getters: Vec<_> = overridden.iter().map(|o| (overridden_accessors(o).and_then(|a| a.getter).unwrap_or(*o), *o)).collect();
        check_visibility(status(getter).visibility, &overridden_getters, accessor_source(p.getter), false, reporter);
    }
    if let Some(setter) = accessors.setter {
        let overridden_setters: Vec<_> = overridden.iter().filter_map(|o| overridden_accessors(o).and_then(|a| a.setter).map(|s| (s, *o))).collect();
        check_visibility(status(setter).visibility, &overridden_setters, accessor_source(p.setter), false, reporter);
    }
}

/// `ensureKnownVisibility`: `false` (after CANNOT_INFER_VISIBILITY, the `_WARNING` one for
/// `warning`, `wouldMissDiagnosticInK1`) when the visibility of an intersection is unknown.
/// `name`: `DECLARATION_NAME` of the callable (`accessor` for a property accessor).
fn ensure_known_visibility(visibility: Visibility, name: &str, source: ktrs_sema::hir::Source, warning: bool, reporter: &mut Reporter<'_>) -> bool {
    if visibility != Visibility::Unknown {
        return true;
    }
    let factory = if warning { "CANNOT_INFER_VISIBILITY_WARNING" } else { "CANNOT_INFER_VISIBILITY" };
    reporter.report(source, factory, vec![name.to_string()]);
    false
}

/// `checkVisibility` of a callable of `visibility` against its overridden ones (without the
/// invisible base check): pairs of the overridden symbol (an accessor for accessor checks) and the
/// callable whose name and containing class the diagnostic names.
/// `warning`: the `_WARNING` factories (`wouldMissDiagnosticInK1`).
fn check_visibility(visibility: Visibility, overridden: &[(CallableSymbol, CallableSymbol)], source: ktrs_sema::hir::Source, warning: bool, reporter: &mut Reporter<'_>) {
    let (change, weaken) = if warning {
        ("CANNOT_CHANGE_ACCESS_PRIVILEGE_WARNING", "CANNOT_WEAKEN_ACCESS_PRIVILEGE_WARNING")
    } else {
        ("CANNOT_CHANGE_ACCESS_PRIVILEGE", "CANNOT_WEAKEN_ACCESS_PRIVILEGE")
    };
    // `DECLARATION_NAME` of the overridden symbol: a property accessor's name is `accessor`.
    let name_of = |named: CallableSymbol, accessor: bool| if accessor { "accessor".to_string() } else { named.name().as_str().to_string() };
    let mut pairs: Vec<(CallableSymbol, Visibility, bool)> = overridden.iter().map(|(o, named)| (*named, status(*o).visibility, o.kind() == CallableKind::PropertyAccessor)).collect();
    pairs.sort_by_key(|(_, v, _)| compare_visibility(visibility, *v).unwrap_or(i32::MIN));
    for (o, ov, accessor) in pairs {
        let Some(owner) = member_scopes::containing_class_lookup_tag(o) else { continue };
        match compare_visibility(visibility, ov) {
            None => {
                reporter.report(source, change, vec![visibility_text(visibility).into(), name_of(o, accessor), owner.short_name().as_str().into()]);
                break;
            }
            Some(c) if c < 0 => {
                reporter.report(source, weaken, vec![visibility_text(visibility).into(), name_of(o, accessor), owner.short_name().as_str().into()]);
                break;
            }
            _ => {}
        }
    }
}

/// `substituteAllTypeParameters`: the base declaration's type parameters replaced by the
/// override's.
fn substitute_all_type_parameters(ctx: &CheckerContext<'_>, t: TypeId, member: CallableSymbol, base: CallableSymbol) -> TypeId {
    let own: &[TypeParamId] = &member.data().type_parameters;
    if own.is_empty() {
        return t;
    }
    let map: SmallVec<[(TypeParamId, TypeId); 4]> =
        base.data().type_parameters.iter().zip(own).map(|(from, to)| (*from, TypeId::of(TypeKind::TypeParameter { param: *to, nullable: false }))).collect();
    let s = substitutor_by_map(map, false);
    ctx.with_types(|c| s.substitute_or_self(c, t))
}

/// `FirOverridesBackwardCompatibilityHelper.overrideCanBeOmitted` with the JVM check.
fn override_can_be_omitted(ctx: &CheckerContext<'_>, overridden: &[CallableSymbol], ss: &'static member_scopes::ScopeSession) -> bool {
    let mut visited = Vec::new();
    overridden.iter().all(|o| can_be_implicitly_overridden(ctx, *o, ss, &mut visited))
}

fn can_be_implicitly_overridden(ctx: &CheckerContext<'_>, symbol: CallableSymbol, ss: &'static member_scopes::ScopeSession, visited: &mut Vec<CallableSymbol>) -> bool {
    if status(symbol).modality == Modality::Final {
        return false;
    }
    if visited.contains(&symbol) {
        return true;
    }
    visited.push(symbol);
    let original = member_scopes::original_or_self(symbol);
    let platform_dependent = ktrs_sema::class_id!("kotlin/internal/PlatformDependent");
    if original.data().annotations.get().is_some_and(|a| a.iter().any(|x| x.class_id == platform_dependent)) {
        return true;
    }
    // `FirJvmOverridesBackwardCompatibilityHelper.additionalCheck`.
    if original.data().origin.is_java() {
        if let Some(owner) = member_scopes::containing_class_lookup_tag(original) {
            if java_to_kotlin_class_map().map_kotlin_to_java(owner.as_fq_name()).is_some() {
                return true;
            }
        }
    } else {
        return false;
    }
    let owner = member_scopes::containing_class_lookup_tag(original).and_then(|id| ctx.r.class_like(ctx.session, id));
    if status(original).modality != Modality::Abstract && owner.is_some_and(|c| ctx.r.class_kind(c) != Some(ClassKind::Interface)) {
        return false;
    }
    let Some(owner) = owner else { return false };
    let base = get_direct_overridden_safe(ss.unsubstituted_scope(owner), original);
    if base.is_empty() {
        return false;
    }
    base.iter().all(|b| can_be_implicitly_overridden(ctx, *b, ss, visited))
}

/// Whether `class` is among its own transitive supertypes.
pub fn reaches_itself(ctx: &CheckerContext<'_>, class: ktrs_sema::symbols::ClassSymbol) -> bool {
    let mut seen = vec![class];
    let mut stack = vec![class];
    while let Some(c) = stack.pop() {
        let Some(supers) = c.data().supertypes.get() else { continue };
        for t in supers.iter() {
            let Some(s) = t.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)) else { continue };
            if s == class {
                return true;
            }
            if !seen.contains(&s) {
                seen.push(s);
                stack.push(s);
            }
        }
    }
    false
}

/// `FirFunctionParameterChecker.checkParameterNameChangedOnOverride`.
pub fn parameter_name_changed_on_override_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::Function(f) = &d.decl.kind else { return };
    let Some(member) = d.callable() else { return };
    // Header-only analyses have no resolved status.
    let Some(st) = member.data().status.get().copied() else { return };
    if !st.has(status_flags::OVERRIDE) || !st.has(status_flags::HAS_STABLE_PARAMETER_NAMES) {
        return;
    }
    let Some(phase) = ctx.bodies.phase() else { return };
    let Some(Sym::Class(class)) = ctx.containing_declarations.last().and_then(|c| c.symbol) else { return };
    if reaches_itself(ctx, class) {
        return;
    }
    let scope = phase.scope_session(ctx.session).unsubstituted_scope(class);
    member_scopes::prewarm(scope, member_scopes::OverriddenKind::Function, member.name());
    for o in member_scopes::get_direct_overridden(scope, member, true) {
        if !status(o).has(status_flags::HAS_STABLE_PARAMETER_NAMES) {
            continue;
        }
        let Some(sig) = o.data().signature.get() else { continue };
        let owner = member_scopes::containing_class_lookup_tag(o).map(|c| c.short_name().as_str().to_string()).unwrap_or_default();
        let pairs = f.value_parameters.iter().zip(&sig.value_parameters).chain(f.context_parameters.iter().zip(&sig.context_parameters));
        for (p, op) in pairs {
            let pd = d.arena.decl(*p);
            if pd.name != op.name {
                reporter.report(pd.source, "PARAMETER_NAME_CHANGED_ON_OVERRIDE", vec![owner.clone(), op.name.as_str().into()]);
            }
        }
    }
}
