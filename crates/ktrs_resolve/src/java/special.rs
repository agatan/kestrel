//! Port of the function part of compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/java/scopes/
//! JavaClassUseSiteMemberScope.kt (`collectFunctions`, `processSpecialFunctions`,
//! `isVisibleInCurrentClass`, `isOverriddenFunction`, the renamed and hidden copies of
//! `FirRenamedForOverrideSymbolsStorage`) and of compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/
//! java/scopes/JavaScopeUtils.kt (`BuiltinMethodsWithSpecialGenericSignature`,
//! `BuiltinMethodsWithDifferentJvmName`, `ClassicBuiltinSpecialProperties`) from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! Java methods may implement built-in members under a different signature: with erased value
//! parameters (`contains(Object)` for `Collection.contains(E)`) or under a different name
//! (`charAt` for `CharSequence.get`, `remove(int)` for `MutableList.removeAt`, `intValue` for
//! `Number.toInt`). The scope shows such members under their Kotlin signature, with copies of
//! the Java methods; copies that would clash are hidden ([`is_hidden_to_overcome_signature_clash`]).

use std::sync::LazyLock;

use parking_lot::RwLock;
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use ktrs_sema::hir::Visibility;
use ktrs_sema::name::{CallableId, FqName, Name};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{status_flags as sf, CallableData, CallableKind, CallableSymbol, ClassSymbol, Origin};
use ktrs_sema::types::{TypeId, TypeKind};
use ktrs_sema::typesystem::{AbstractTypeChecker, TypeContext};

use super::class_map::java_to_kotlin_class_map;
use super::enhancement::signature::enhanced_member_info;
use super::facade::{copy_member_info, default_type, java_member_info};
use super::jvm_signatures::{
    builtin_function_name_by_jvm_name, compute_jvm_signature, has_erased_value_parameters_in_java,
    is_builtin_special_property_short_name, is_same_as_builtin_method_with_erased_value_parameters, is_same_as_renamed_in_jvm_builtin,
    jvm_descriptor_without_return, jvm_name_of_renamed_built_in, ERASED_COLLECTION_PARAMETER_NAMES,
};
use super::scopes::{AccessorScope, JavaClassUseSiteMemberScope, JavaOverrideChecker, MembersEntry, Results};
use super::synthetic::{possible_get_method_names, property_names_candidates_by_accessor_name, set_method_name};
use crate::member_scopes::concurrent::{leak, leak_slice};
use crate::member_scopes::intersection::{MembersByScope, ResultOfIntersection};
use crate::member_scopes::override_checker::{similar_functions_or_both_properties, OverrideChecker};
use crate::member_scopes::{
    containing_class_lookup_tag, process_all_overridden, raw_status, unwrap_fake_overrides, MemberWithBaseScope, OverriddenKind, ProcessorAction,
    ScopeRef,
};

// ----------------------------------------------------------------------------- side tables

static HIDDEN: LazyLock<RwLock<FxHashSet<CallableSymbol>>> = LazyLock::new(Default::default);
static INITIAL_SIGNATURE: LazyLock<RwLock<FxHashMap<CallableSymbol, CallableSymbol>>> = LazyLock::new(Default::default);
/// `FirRenamedForOverrideSymbolsStorage`: (class, original, name, hidden, parameter source) → copy.
static COPIES: LazyLock<RwLock<FxHashMap<(ClassSymbol, CallableSymbol, Name, bool, Option<CallableSymbol>), CallableSymbol>>> =
    LazyLock::new(Default::default);

/// `isHiddenToOvercomeSignatureClash`: the copy is invisible to calls (but still overrides). The
/// enhanced version of a copy keeps it (`attributes.copy()` of the enhancement).
pub fn is_hidden_to_overcome_signature_clash(s: CallableSymbol) -> bool {
    let hidden = HIDDEN.read();
    hidden.contains(&s) || super::enhancement::signature::enhanced_member_info(s).is_some_and(|i| hidden.contains(&i.unenhanced))
}

/// `initialSignatureAttr`: the Java method a renamed or re-typed copy was made from. The enhanced
/// version of a copy keeps it (`attributes.copy()` of the enhancement).
pub fn initial_signature(s: CallableSymbol) -> Option<CallableSymbol> {
    let initial = INITIAL_SIGNATURE.read();
    initial
        .get(&s)
        .or_else(|| super::enhancement::signature::enhanced_member_info(s).and_then(|i| initial.get(&i.unenhanced)))
        .copied()
}

/// `OperatorConventions.isConventionName`.
fn is_convention_name(name: Name) -> bool {
    let n = name.as_str();
    matches!(
        n,
        "get"
            | "set"
            | "getValue"
            | "setValue"
            | "provideDelegate"
            | "invoke"
            | "contains"
            | "iterator"
            | "next"
            | "hasNext"
            | "equals"
            | "compareTo"
            | "times"
            | "plus"
            | "minus"
            | "div"
            | "rem"
            | "rangeTo"
            | "rangeUntil"
            | "unaryPlus"
            | "unaryMinus"
            | "not"
            | "inv"
            | "inc"
            | "dec"
            | "timesAssign"
            | "divAssign"
            | "remAssign"
            | "plusAssign"
            | "minusAssign"
    ) || n
        .strip_prefix("component")
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// A copy of `original` in `class` (`buildJavaMethodCopy` / `buildNamedFunctionCopy`): renamed to
/// `name`, with the parameter types of `parameters_from` when given, possibly hidden.
fn copy_function(
    class: ClassSymbol,
    original: CallableSymbol,
    name: Name,
    hidden: bool,
    parameters_from: Option<CallableSymbol>,
    initial: Option<CallableSymbol>,
) -> CallableSymbol {
    let key = (class, original, name, hidden, parameters_from);
    if let Some(s) = COPIES.read().get(&key) {
        return *s;
    }
    let d = original.data();
    let mut data = CallableData::new(CallableKind::Function, CallableId::member(class.class_id(), name), d.origin);
    data.type_parameters = d.type_parameters.clone();
    data.dispatch_receiver_type = Some(default_type(class));
    let copy = CallableSymbol::alloc(data);
    let nd = copy.data();
    let mut status = *d.status.get().expect("status");
    let is_declared_java = java_member_info(original).is_some();
    if is_declared_java && name != d.id.name && is_convention_name(name) {
        status.flags |= sf::OPERATOR;
    }
    let mut signature = d.signature.get().expect("signature").clone();
    if let Some(from) = parameters_from {
        let types: Vec<TypeId> = from
            .data()
            .signature
            .get()
            .expect("signature")
            .value_parameters
            .iter()
            .map(|p| p.ty)
            .collect();
        for (p, t) in signature.value_parameters.iter_mut().zip(types) {
            p.ty = t;
        }
    }
    nd.status.set(status).expect("fresh");
    nd.signature.set(signature).expect("fresh");
    nd.return_type.set(*d.return_type.get().expect("return type")).expect("fresh");
    nd.annotations.set(d.annotations.get().cloned().unwrap_or_default()).expect("fresh");
    nd.constant.set(None).expect("fresh");
    copy_member_info(original, copy);
    if hidden {
        HIDDEN.write().insert(copy);
    }
    INITIAL_SIGNATURE.write().insert(copy, initial.unwrap_or(original));
    *COPIES.write().entry(key).or_insert(copy)
}

static SUSPEND_VIEWS: LazyLock<RwLock<FxHashMap<CallableSymbol, CallableSymbol>>> = LazyLock::new(Default::default);

/// `JavaClassUseSiteMemberScope.replaceWithWrapperSymbolIfNeeded`: a Java method whose last
/// parameter is a `kotlin.coroutines.Continuation<T>` is seen as `suspend` without that parameter,
/// returning `T` (`buildMaybeJavaFunctionCopy` of the method).
pub(super) fn replace_with_wrapper_symbol_if_needed(original: CallableSymbol) -> CallableSymbol {
    if !is_java_or_enhancement(original) {
        return original;
    }
    let d = original.data();
    let Some(signature) = d.signature.get() else { return original };
    let Some(continuation) = signature.value_parameters.last() else { return original };
    let parameter_type = continuation.ty.lower_bound_if_flexible();
    if parameter_type.class_id() != Some(standard_class_ids().continuation) {
        return original;
    }
    let Some(return_type) = parameter_type.type_arguments().first().and_then(|a| a.type_or_none()) else { return original };
    if let Some(s) = SUSPEND_VIEWS.read().get(&original) {
        return *s;
    }
    let mut data = CallableData::new(CallableKind::Function, d.id, d.origin);
    data.type_parameters = d.type_parameters.clone();
    data.dispatch_receiver_type = d.dispatch_receiver_type;
    data.dispatch_class = d.dispatch_class;
    let view = CallableSymbol::alloc(data);
    let nd = view.data();
    let mut status = *d.status.get().expect("status");
    status.flags |= sf::SUSPEND;
    let mut signature = signature.clone();
    signature.value_parameters.pop();
    nd.status.set(status).expect("fresh");
    nd.signature.set(signature).expect("fresh");
    nd.return_type.set(return_type).expect("fresh");
    nd.annotations.set(d.annotations.get().cloned().unwrap_or_default()).expect("fresh");
    nd.constant.set(None).expect("fresh");
    copy_member_info(original, view);
    *SUSPEND_VIEWS.write().entry(original).or_insert(view)
}

// ----------------------------------------------------------------------------- JavaScopeUtils

fn is_java_or_enhancement(s: CallableSymbol) -> bool {
    java_member_info(s).is_some() || enhanced_member_info(s).is_some() || s.data().origin.is_java()
}

/// `FirClassLikeSymbol.isBuiltinClass()`.
fn is_builtin_class(env: &dyn crate::member_scopes::ScopeEnv, s: CallableSymbol) -> bool {
    let Some(class) = containing_class_lookup_tag(s) else { return false };
    if env.class_symbol(class).is_some_and(|c| c.data().origin == Origin::BuiltIns) {
        return true;
    }
    class.package().starts_with(FqName::parse("kotlin")) && java_to_kotlin_class_map().is_mapped_kotlin_class(class)
}

/// `processOverriddenFunctionsAndSelf` + predicate (`firstOverriddenFunction`).
fn first_overridden_function_or_self(
    scope: ScopeRef,
    f: CallableSymbol,
    mut predicate: impl FnMut(CallableSymbol) -> bool,
) -> Option<CallableSymbol> {
    if predicate(f) {
        return Some(f);
    }
    let mut result = None;
    process_all_overridden(scope, OverriddenKind::Function, f, &mut |o| {
        if predicate(o) {
            result = Some(o);
            ProcessorAction::Stop
        } else {
            ProcessorAction::Next
        }
    });
    result
}

impl JavaClassUseSiteMemberScope {
    fn env(&self) -> &'static dyn crate::member_scopes::ScopeEnv {
        self.cx.ss.env
    }

    fn signature_of(&self, f: CallableSymbol) -> Option<String> {
        compute_jvm_signature(self.env(), f)
    }

    /// `getOverriddenBuiltinWithDifferentJvmName` for functions.
    fn overridden_builtin_with_different_jvm_name(&self, f: CallableSymbol, scope: ScopeRef) -> Option<CallableSymbol> {
        let name = f.name();
        if !is_same_as_renamed_in_jvm_builtin(name) && !is_builtin_special_property_short_name(name) {
            return None;
        }
        if f.kind() != CallableKind::Function {
            return None;
        }
        first_overridden_function_or_self(scope, f, |o| {
            is_builtin_class(self.env(), o) && self.signature_of(o).is_some_and(|s| jvm_name_of_renamed_built_in(&s).is_some())
        })
    }

    /// `getJvmMethodNameIfSpecial` for functions.
    fn jvm_method_name_if_special(&self, f: CallableSymbol, scope: ScopeRef) -> Option<Name> {
        let builtin = self.overridden_builtin_with_different_jvm_name(f, scope)?;
        jvm_name_of_renamed_built_in(&self.signature_of(builtin)?).map(Name::new)
    }

    /// `BuiltinMethodsWithSpecialGenericSignature.getOverriddenBuiltinFunctionWithErasedValueParametersInJava`.
    fn overridden_builtin_with_erased_value_parameters(&self, f: CallableSymbol, scope: ScopeRef) -> Option<CallableSymbol> {
        if !is_same_as_builtin_method_with_erased_value_parameters(f.name()) {
            return None;
        }
        first_overridden_function_or_self(scope, f, |o| {
            self.signature_of(o).is_some_and(|s| has_erased_value_parameters_in_java(&s))
        })
    }

    /// `hasErasedParameters`: overrides `Collection.contains(Object)`, `containsAll(Collection<?>)`
    /// and the like.
    fn has_erased_parameters(&self, f: CallableSymbol) -> bool {
        if !is_java_or_enhancement(f) {
            return false;
        }
        let Some(p) = f.data().signature.get().and_then(|s| s.value_parameters.first()) else {
            return false;
        };
        let upper = p.ty.upper_bound_if_flexible();
        let TypeKind::Class { class, args, .. } = upper.kind() else {
            return false;
        };
        if ERASED_COLLECTION_PARAMETER_NAMES.contains(&f.name().as_str()) {
            return *class == standard_class_ids().collection && args.len() == 1 && args[0] == ktrs_sema::types::Projection::Star;
        }
        *class == standard_class_ids().any
    }

    fn descriptor_without_return(&self, f: CallableSymbol) -> String {
        let params = f
            .data()
            .signature
            .get()
            .map(|s| s.value_parameters.iter().map(|p| p.ty).collect::<Vec<_>>())
            .unwrap_or_default();
        jvm_descriptor_without_return(self.env(), f.name().as_str(), params)
    }

    // ------------------------------------------------------------------------- visibility

    /// `isVisibleInCurrentClass`.
    fn is_visible_in_current_class(&self, f: CallableSymbol) -> bool {
        for property_name in property_names_candidates_by_accessor_name(f.name()) {
            if !self.callable_names_contains(property_name) {
                continue;
            }
            let has_corresponding = self.entry(property_name, OverriddenKind::Property).members.iter().any(|p| {
                // `propertySymbol !is FirPropertySymbol` (synthetic properties are property symbols).
                matches!(p.kind(), CallableKind::Property | CallableKind::SyntheticProperty)
                    && raw_status(self.env(), *p).visibility != Some(Visibility::Private)
                    && self.is_overridden_in_class_by(*p, f)
            });
            if has_corresponding {
                return false;
            }
        }
        !self.does_override_renamed_builtins(f) && !self.should_be_visible_as_override_of_builtin_with_erased_value_parameters(f)
    }

    /// `FirPropertySymbol.isOverriddenInClassBy` (accessor descriptors against the function's).
    fn is_overridden_in_class_by(&self, property: CallableSymbol, f: CallableSymbol) -> bool {
        let d = property.data();
        let Some(sig) = d.signature.get() else { return false };
        let Some(property_type) = d.return_type.get().copied() else {
            return false;
        };
        let is_var = d.status.get().is_some_and(|s| s.has(sf::IS_VAR));
        // (getter descriptor, setter descriptor) pairs, without return types.
        let accessor_descriptors: SmallVec<[(String, Option<String>); 2]> = match super::synthetic::synthetic_property_accessors(property) {
            // `FirSyntheticProperty`: the descriptors of its Java accessors.
            Some(accessors) => {
                if accessors.getter == Some(f) || accessors.setter == Some(f) {
                    return true;
                }
                let getter = accessors.getter.expect("synthetic property getter");
                smallvec::smallvec![(self.descriptor_without_return(getter), accessors.setter.map(|s| self.descriptor_without_return(s)))]
            }
            None => {
                let receivers: Vec<TypeId> = sig.context_parameters.iter().map(|p| p.ty).chain(sig.receiver).collect();
                let getter_names = match self.builtin_special_property_getter_name(property) {
                    Some(n) => smallvec::smallvec![n],
                    None => possible_get_method_names(d.id.name),
                };
                getter_names
                    .iter()
                    .map(|g| {
                        (
                            jvm_descriptor_without_return(self.env(), g.as_str(), receivers.iter().copied()),
                            is_var.then(|| {
                                jvm_descriptor_without_return(self.env(), set_method_name(*g).as_str(), receivers.iter().copied().chain([property_type]))
                            }),
                        )
                    })
                    .collect()
            }
        };
        let current = self.descriptor_without_return(f);
        let ctx = TypeContext::new(self.env());
        let getter_matches = accessor_descriptors.iter().any(|(g, _)| {
            *g == current
                && f.data()
                    .return_type
                    .get()
                    .is_some_and(|rt| AbstractTypeChecker::is_subtype_of_ctx(ctx, *rt, property_type, false))
        });
        if getter_matches && !is_var {
            return true;
        }
        if !accessor_descriptors.iter().any(|(_, s)| s.as_deref() == Some(current.as_str())) {
            return false;
        }
        // The function is one accessor of a `var`: it is the property's override only together
        // with the other accessor of this scope, of the same modality.
        let (getter_override, setter_override) = if getter_matches {
            (Some(f), self.find_setter_override(property, AccessorScope::UseSite))
        } else {
            (self.find_getter_override(property, AccessorScope::UseSite), Some(f))
        };
        let modality = |c: Option<CallableSymbol>| c.map(|c| crate::member_scopes::status(c).modality);
        modality(getter_override) == modality(setter_override)
    }

    /// `getJvmMethodNameIfSpecial` for properties (`ClassicBuiltinSpecialProperties`): `size` for
    /// `Collection.size`, `keySet` for `Map.keys`, ... found through the overridden properties.
    pub(super) fn builtin_special_property_getter_name(&self, property: CallableSymbol) -> Option<Name> {
        if !is_builtin_special_property_short_name(property.name()) {
            return None;
        }
        let ss = self.cx.ss;
        let mut stack = vec![unwrap_fake_overrides(property)];
        let mut seen = FxHashSet::default();
        while let Some(p) = stack.pop() {
            if !seen.insert(p) {
                continue;
            }
            let class = containing_class_lookup_tag(p)?;
            let fq = class.as_fq_name().child(p.name());
            if let Some(n) = builtin_special_property_jvm_getter(&fq.as_string()) {
                return Some(Name::new(n));
            }
            let Some(sym) = self.env().class_symbol(class) else { continue };
            let scope = ss.unsubstituted_scope(sym);
            scope.process_properties_by_name(p.name(), &mut |_| {});
            for o in crate::member_scopes::get_direct_overridden(scope, p, true) {
                stack.push(unwrap_fake_overrides(o));
            }
        }
        None
    }

    /// `doesOverrideRenamedBuiltins` (e.g. `remove(int)` or `intValue()`).
    fn does_override_renamed_builtins(&self, f: CallableSymbol) -> bool {
        let Some(builtin_name) = builtin_function_name_by_jvm_name(f.name()) else {
            return false;
        };
        let from_supertypes: Vec<CallableSymbol> = self
            .context
            .collect_members_grouped_by_scope(builtin_name, OverriddenKind::Function)
            .into_iter()
            .flat_map(|(scope, symbols)| {
                symbols
                    .into_iter()
                    .filter(move |s| self.overridden_builtin_with_different_jvm_name(*s, scope).is_some())
            })
            .collect();
        from_supertypes.iter().any(|b| self.override_checker.is_overridden_function(f, *b))
    }

    /// `shouldBeVisibleAsOverrideOfBuiltInWithErasedValueParameters`.
    fn should_be_visible_as_override_of_builtin_with_erased_value_parameters(&self, f: CallableSymbol) -> bool {
        if !is_same_as_builtin_method_with_erased_value_parameters(f.name()) {
            return false;
        }
        let candidates: Vec<CallableSymbol> = self
            .context
            .collect_intersection_results_for_callables(f.name(), OverriddenKind::Function)
            .iter()
            .flat_map(|r| r.overridden_members().iter().copied())
            .filter(|m| {
                !m.member.data().signature.get().is_some_and(|s| {
                    s.value_parameters
                        .iter()
                        .all(|p| p.ty.lower_bound_if_flexible().class_id() == Some(standard_class_ids().any))
                })
            })
            .filter_map(|m| self.overridden_builtin_with_erased_value_parameters(m.member, m.base_scope))
            .collect();
        // The scope's own `FirFunction.computeJvmDescriptor` (`includeReturnType = false` by
        // default) shadows the top-level one here: `String get(Object)` of a `Map<String, String>`
        // implementation is hidden like `V get(Object)`.
        let descriptor = self.descriptor_without_return(f);
        candidates
            .iter()
            .any(|c| self.descriptor_without_return(*c) == descriptor && self.has_erased_parameters(f))
    }

    fn is_invisible(&self, s: CallableSymbol) -> bool {
        s.kind() == CallableKind::Function && !self.is_visible_in_current_class(s)
    }

    /// `JavaClassUseSiteMemberScope.isOverriddenFunction`: a base whose Java form has erased
    /// value parameters is only overridden by a method with erased parameters.
    fn is_overridden_function_in_scope(&self, candidate: CallableSymbol, base: CallableSymbol, base_scope: Option<ScopeRef>) -> bool {
        if !self.override_checker.is_overridden_function(candidate, base) {
            return false;
        }
        let Some(scope) = base_scope else { return true };
        !(self.overridden_builtin_with_erased_value_parameters(base, scope).is_some() && !self.has_erased_parameters(candidate))
    }

    // ------------------------------------------------------------------------- collection

    /// `collectFunctions`.
    pub(super) fn collect_functions(&self, name: Name) -> MembersEntry {
        let mut destination: Vec<CallableSymbol> = Vec::new();
        let mut direct: Vec<(CallableSymbol, Results)> = Vec::new();
        let from_supertypes: Results = Self::intern(self.context.collect_intersection_results_for_callables(name, OverriddenKind::Function));
        // `collectDeclaredFunctions`.
        let declared: Vec<CallableSymbol> = self
            .declared(name)
            .iter()
            .copied()
            .filter(|s| s.kind() == CallableKind::Function && self.is_visible_in_current_class(*s))
            .collect();
        for &symbol in &declared {
            let mut out: Vec<&'static ResultOfIntersection> = Vec::new();
            for r in from_supertypes {
                self.direct_overridden_for_declared_with_scopes(r, symbol, &mut out);
            }
            direct.push((symbol, leak_slice(out)));
            // `destination += symbol.replaceWithWrapperSymbolIfNeeded()`: the suspend view
            // replaces the declared method, also as the declaration supertype members are
            // overridden by (`explicitlyDeclaredFunctions`).
            destination.push(replace_with_wrapper_symbol_if_needed(symbol));
        }
        let declared = destination.clone();
        let grouped = self.context.collect_members_grouped_by_scope(name, OverriddenKind::Function);
        let has_suspend = grouped
            .iter()
            .any(|(_, ms)| ms.iter().any(|m| m.data().status.get().is_some_and(|s| s.has(sf::SUSPEND))));
        if !is_same_as_renamed_in_jvm_builtin(name) && !is_same_as_builtin_method_with_erased_value_parameters(name) && !has_suspend {
            for r in from_supertypes {
                self.collect_non_overridden(r, &declared, &mut destination);
            }
            return MembersEntry {
                members: leak_slice(destination),
                direct_overridden: leak_slice(direct),
                from_supertypes,
            };
        }
        let saved = self.process_special_functions(name, grouped, &declared, &mut destination, &mut direct);
        let mut seen = FxHashSet::default();
        destination.retain(|s| seen.insert(*s));
        MembersEntry {
            members: leak_slice(destination),
            direct_overridden: leak_slice(direct),
            from_supertypes: saved,
        }
    }

    fn direct_overridden_for_declared_with_scopes(
        &self,
        result: &'static ResultOfIntersection,
        declared: CallableSymbol,
        out: &mut Vec<&'static ResultOfIntersection>,
    ) {
        match result {
            ResultOfIntersection::SingleMember {
                chosen_symbol,
                scope_of_chosen_symbol,
                ..
            } => {
                if self.is_overridden_function_in_scope(declared, *chosen_symbol, Some(*scope_of_chosen_symbol)) {
                    out.push(result);
                }
            }
            ResultOfIntersection::NonTrivial { overridden_members, .. } => {
                let (overridden, non_overridden): (Vec<MemberWithBaseScope>, Vec<MemberWithBaseScope>) = overridden_members
                    .iter()
                    .partition(|m| self.is_overridden_function_in_scope(declared, m.member, Some(m.base_scope)));
                if non_overridden.is_empty() {
                    out.push(result);
                } else if !overridden.is_empty() {
                    let grouped = overridden.iter().map(|m| (m.base_scope, SmallVec::from_elem(m.member, 1))).collect();
                    for r in self.context.convert_grouped_callables_to_intersection_results(grouped) {
                        out.push(leak(r));
                    }
                }
            }
        }
    }

    /// `getOverridden(explicitlyDeclared)` (`similarFunctionsOrBothProperties`).
    fn overridden_by(&self, base: CallableSymbol, declared: &[CallableSymbol]) -> bool {
        declared
            .iter()
            .any(|d| similar_functions_or_both_properties(self.override_checker as &dyn OverrideChecker, *d, base))
    }

    /// `collectNonOverriddenDeclarations` with `isInvisible`.
    fn collect_non_overridden(&self, result: &'static ResultOfIntersection, declared: &[CallableSymbol], destination: &mut Vec<CallableSymbol>) {
        match result {
            ResultOfIntersection::SingleMember { chosen_symbol, .. } => {
                if self.is_invisible(*chosen_symbol) {
                    return;
                }
                if !self.overridden_by(*chosen_symbol, declared) {
                    destination.push(*chosen_symbol);
                }
            }
            ResultOfIntersection::NonTrivial { overridden_members, .. } => {
                let (visible, other): (Vec<MemberWithBaseScope>, Vec<MemberWithBaseScope>) = overridden_members
                    .iter()
                    .partition(|m| !self.is_invisible(m.member) && !self.overridden_by(m.member, declared));
                if other.is_empty() {
                    destination.push(result.chosen_symbol());
                } else if !visible.is_empty() {
                    let grouped = visible.iter().map(|m| (m.base_scope, SmallVec::from_elem(m.member, 1))).collect();
                    for r in self.context.convert_grouped_callables_to_intersection_results(grouped) {
                        destination.push(leak(r).chosen_symbol());
                    }
                }
            }
        }
    }

    /// `extractSomeSymbolFromSuperType`.
    fn some_symbol_from_supertype(r: &ResultOfIntersection) -> CallableSymbol {
        match r {
            ResultOfIntersection::NonTrivial { most_specific, .. } => most_specific[0].member,
            ResultOfIntersection::SingleMember { chosen_symbol, .. } => *chosen_symbol,
        }
    }

    fn set_overrides(&self, symbol: CallableSymbol, overridden: Vec<&'static ResultOfIntersection>, direct: &mut Vec<(CallableSymbol, Results)>) {
        direct.retain(|(s, _)| *s != symbol);
        direct.push((symbol, leak_slice(overridden)));
    }

    /// `processSpecialFunctions`; returns the results from supertypes kept for the name.
    fn process_special_functions(
        &self,
        name: Name,
        functions_from_supertypes: MembersByScope,
        declared: &[CallableSymbol],
        destination: &mut Vec<CallableSymbol>,
        direct: &mut Vec<(CallableSymbol, Results)>,
    ) -> Results {
        let mut saved: Vec<&'static ResultOfIntersection> = Vec::new();
        // `doesOverride` of K1 ignores return types (KT-62197).
        let special_checker = JavaOverrideChecker::new(self.env(), Some(self.super_type_scopes()), false);
        let results: Vec<&'static ResultOfIntersection> = self
            .context
            .convert_grouped_callables_to_intersection_results(functions_from_supertypes)
            .into_iter()
            .map(|r| &*leak(r))
            .collect();
        for r in results {
            let some = Self::some_symbol_from_supertype(r);
            let explicitly_declared = declared.iter().copied().find(|d| special_checker.is_overridden_function(*d, some));
            if self.process_overrides_for_functions_with_different_jvm_name(some, explicitly_declared, name, r, destination, direct, &mut saved) {
                continue;
            }
            if self.process_overrides_for_functions_with_erased_value_parameter(name, destination, direct, r, explicitly_declared) {
                continue;
            }
            match explicitly_declared {
                None => {
                    let chosen = r.chosen_symbol();
                    if self.is_invisible(chosen) {
                        continue;
                    }
                    destination.push(chosen);
                    saved.push(r);
                }
                Some(d) => {
                    destination.push(d);
                    self.set_overrides(d, vec![r], direct);
                }
            }
        }
        leak_slice(saved)
    }

    /// `processOverridesForFunctionsWithErasedValueParameter`.
    fn process_overrides_for_functions_with_erased_value_parameter(
        &self,
        name: Name,
        destination: &mut Vec<CallableSymbol>,
        direct: &mut Vec<(CallableSymbol, Results)>,
        r: &'static ResultOfIntersection,
        explicitly_declared: Option<CallableSymbol>,
    ) -> bool {
        let Some(relevant) = r
            .overridden_members()
            .iter()
            .find(|m| self.overridden_builtin_with_erased_value_parameters(m.member, m.base_scope).is_some())
            .map(|m| m.member)
        else {
            return false;
        };
        let unwrapped = {
            let u = unwrap_fake_overrides(relevant);
            initial_signature(u).unwrap_or(u)
        };
        let collected = self
            .erased_if_declared_function_parameters_are_erased(name, explicitly_declared, relevant, unwrapped)
            .or_else(|| self.erased_if_inherited_function_parameters_are_erased(name, relevant, unwrapped));
        let Some(symbol) = collected else { return false };
        destination.push(symbol);
        self.set_overrides(symbol, vec![r], direct);
        true
    }

    /// `processOverridesForFunctionsWithErasedValueParameterIfDeclaredFunctionParametersAreErased`.
    fn erased_if_declared_function_parameters_are_erased(
        &self,
        name: Name,
        explicitly_declared: Option<CallableSymbol>,
        relevant: CallableSymbol,
        unwrapped: CallableSymbol,
    ) -> Option<CallableSymbol> {
        let unwrapped_descriptor = self.descriptor_without_return(unwrapped);
        let erased_declared = self.declared(name).iter().copied().find(|d| {
            d.kind() == CallableKind::Function
                && self.descriptor_without_return(*d) == unwrapped_descriptor
                && self.has_erased_parameters(*d)
                && self.override_checker.does_return_types_have_same_kind(unwrapped, *d)
        })?;
        // `createDeclaredFunctionCopyWithParameterTypesFromSupertype`: no copy when the
        // supertype's parameters are all `Any`.
        let relevant_params = &relevant.data().signature.get()?.value_parameters;
        if relevant_params
            .iter()
            .all(|p| p.ty.lower_bound_if_flexible().class_id() == Some(standard_class_ids().any))
        {
            return None;
        }
        let unerased_copy = copy_function(self.class, erased_declared, name, false, Some(relevant), Some(erased_declared));
        let accidental = explicitly_declared.filter(|e| self.override_checker.is_overridden_function(unerased_copy, *e));
        Some(match accidental {
            None => unerased_copy,
            Some(a) => copy_function(self.class, a, name, true, None, Some(erased_declared)),
        })
    }

    /// `processOverridesForFunctionsWithErasedValueParameterIfInheritedFunctionParametersAreErased`.
    fn erased_if_inherited_function_parameters_are_erased(
        &self,
        name: Name,
        relevant: CallableSymbol,
        unwrapped: CallableSymbol,
    ) -> Option<CallableSymbol> {
        if !self.has_erased_parameters(unwrapped) {
            return None;
        }
        let relevant_descriptor = self.descriptor_without_return(relevant);
        let specific_declared = self.declared(name).iter().copied().find(|d| {
            d.kind() == CallableKind::Function
                && self.descriptor_without_return(*d) == relevant_descriptor
                && !self.has_erased_parameters(*d)
                && self.override_checker.does_return_types_have_same_kind(unwrapped, *d)
        })?;
        if self.override_checker.is_overridden_function(specific_declared, relevant) {
            Some(copy_function(self.class, relevant, name, true, None, None))
        } else {
            Some(relevant)
        }
    }

    /// `processOverridesForFunctionsWithDifferentJvmName`.
    #[allow(clippy::too_many_arguments)]
    fn process_overrides_for_functions_with_different_jvm_name(
        &self,
        some_with_natural_name: CallableSymbol,
        explicitly_declared_with_natural_name: Option<CallableSymbol>,
        natural_name: Name,
        r: &'static ResultOfIntersection,
        destination: &mut Vec<CallableSymbol>,
        direct: &mut Vec<(CallableSymbol, Results)>,
        saved: &mut Vec<&'static ResultOfIntersection>,
    ) -> bool {
        let Some(jvm_name) = r
            .overridden_members()
            .iter()
            .find_map(|m| self.jvm_method_name_if_special(m.member, m.base_scope))
        else {
            return false;
        };
        let (overriding_renamed_builtin, overriding_non_builtin): (Vec<MemberWithBaseScope>, Vec<MemberWithBaseScope>) = r
            .overridden_members()
            .iter()
            .partition(|m| self.jvm_method_name_if_special(m.member, m.base_scope) == Some(jvm_name));
        let declared_with_jvm_name = self
            .declared(jvm_name)
            .iter()
            .copied()
            .find(|d| d.kind() == CallableKind::Function && self.override_checker.is_overridden_function(*d, some_with_natural_name));
        let supertypes_with_jvm_name: Option<&'static ResultOfIntersection> = self
            .context
            .collect_intersection_results_for_callables(jvm_name, OverriddenKind::Function)
            .into_iter()
            .map(|x| &*leak(x))
            .find(|x| {
                similar_functions_or_both_properties(
                    self.override_checker as &dyn OverrideChecker,
                    Self::some_symbol_from_supertype(x),
                    some_with_natural_name,
                )
            });

        let results_with_natural_name_or_renamed: Vec<&'static ResultOfIntersection> = match supertypes_with_jvm_name {
            Some(with_jvm) => {
                let mut by_scope: MembersByScope = overriding_renamed_builtin
                    .iter()
                    .map(|m| (m.base_scope, SmallVec::from_elem(m.member, 1)))
                    .collect();
                for m in with_jvm.overridden_members() {
                    by_scope.push((
                        m.base_scope,
                        SmallVec::from_elem(copy_function(self.class, m.member, natural_name, false, None, None), 1),
                    ));
                }
                self.context
                    .convert_grouped_callables_to_intersection_results(by_scope)
                    .into_iter()
                    .map(|x| &*leak(x))
                    .collect()
            }
            None if overriding_non_builtin.is_empty() => vec![r],
            None => self
                .context
                .convert_grouped_callables_to_intersection_results(
                    overriding_renamed_builtin
                        .iter()
                        .map(|m| (m.base_scope, SmallVec::from_elem(m.member, 1)))
                        .collect(),
                )
                .into_iter()
                .map(|x| &*leak(x))
                .collect(),
        };

        let natural_name_exists = explicitly_declared_with_natural_name.is_some() || !overriding_non_builtin.is_empty();
        if let Some(d) = declared_with_jvm_name {
            // `charAt(Int): Char` declared: its copy `get(Int): Char` (hidden if another `get` exists).
            let renamed = copy_function(self.class, d, natural_name, natural_name_exists, None, None);
            destination.push(renamed);
            self.set_overrides(renamed, results_with_natural_name_or_renamed.clone(), direct);
        }
        if natural_name_exists {
            let non_builtin: Vec<&'static ResultOfIntersection> = self
                .context
                .convert_grouped_callables_to_intersection_results(
                    overriding_non_builtin
                        .iter()
                        .map(|m| (m.base_scope, SmallVec::from_elem(m.member, 1)))
                        .collect(),
                )
                .into_iter()
                .map(|x| &*leak(x))
                .collect();
            if let Some(e) = explicitly_declared_with_natural_name {
                let overrides = if declared_with_jvm_name.is_none() {
                    results_with_natural_name_or_renamed
                } else {
                    non_builtin
                };
                self.set_overrides(e, overrides, direct);
            } else if let Some(intersection) = non_builtin.first().copied() {
                let chosen = intersection.chosen_symbol();
                destination.push(chosen);
                if intersection.is_intersection_override() {
                    self.set_overrides(chosen, non_builtin, direct);
                }
            }
        } else if declared_with_jvm_name.is_none() {
            for x in &results_with_natural_name_or_renamed {
                destination.push(x.chosen_symbol());
            }
            saved.extend(results_with_natural_name_or_renamed);
        }
        true
    }

    fn callable_names_contains(&self, name: Name) -> bool {
        use crate::member_scopes::ContainingNamesAwareScope;
        self.callable_names().contains(&name)
    }
}

/// `BuiltinSpecialProperties.PROPERTY_FQ_NAME_TO_JVM_GETTER_NAME_MAP`.
fn builtin_special_property_jvm_getter(fq: &str) -> Option<&'static str> {
    Some(match fq {
        "kotlin.Enum.name" => "name",
        "kotlin.Enum.ordinal" => "ordinal",
        "kotlin.collections.Collection.size" | "kotlin.collections.Map.size" => "size",
        "kotlin.CharSequence.length" => "length",
        "kotlin.collections.Map.keys" => "keySet",
        "kotlin.collections.Map.values" => "values",
        "kotlin.collections.Map.entries" => "entrySet",
        "kotlin.concurrent.atomics.AtomicIntArray.size"
        | "kotlin.concurrent.atomics.AtomicLongArray.size"
        | "kotlin.concurrent.atomics.AtomicArray.size" => "length",
        _ => return None,
    })
}
