//! Port of compiler/fir/tree/src/org/jetbrains/kotlin/fir/scopes/FirUnstableSmartcastTypeScope.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! The member scope of an unstable smart cast receiver: the members of the original type, then
//! the members only the smart cast type has. Resolution rejects the latter with
//! `UnstableSmartCast` (SMARTCAST_IMPOSSIBLE instead of UNRESOLVED_REFERENCE).
//!
//! Upstream records the members from the smart cast scope in a mutable set of the scope
//! instance. Here a scope is shared per (smart cast scope, original scope) pair, and
//! [`is_symbol_from_unstable_smartcast`] answers the same question by asking whether the
//! original scope returns the symbol for its name (the scopes cache their results, so the answer
//! does not change).

use std::sync::{LazyLock, OnceLock};

use parking_lot::RwLock;
use rustc_hash::{FxHashMap, FxHashSet};

use ktrs_sema::name::Name;
use ktrs_sema::symbols::{CallableKind, CallableSymbol};

use super::concurrent::leak;
use super::{scope_addr, ClassifierSymbol, ContainingNamesAwareScope, FirScope, NameSet, ProcessorAction, ScopeRef, ScopeSubstitutor, TypeScope};

/// `FirUnstableSmartcastTypeScope`.
pub struct UnstableSmartcastTypeScope {
    smartcast_scope: ScopeRef,
    original_scope: ScopeRef,
    callable_names: OnceLock<NameSet>,
    classifier_names: OnceLock<NameSet>,
}

/// Scope address → original scope of every unstable smart cast scope.
static ORIGINAL_SCOPES: LazyLock<RwLock<FxHashMap<usize, ScopeRef>>> = LazyLock::new(Default::default);
static SCOPES: LazyLock<RwLock<FxHashMap<(usize, usize), ScopeRef>>> = LazyLock::new(Default::default);

/// `FirSmartCastExpression.smartcastScope` of an unstable smart cast.
pub fn unstable_smartcast_scope(smartcast_scope: ScopeRef, original_scope: ScopeRef) -> ScopeRef {
    let key = (scope_addr(smartcast_scope), scope_addr(original_scope));
    if let Some(s) = SCOPES.read().get(&key) {
        return *s;
    }
    let mut scopes = SCOPES.write();
    *scopes.entry(key).or_insert_with(|| {
        let s: ScopeRef = leak(UnstableSmartcastTypeScope { smartcast_scope, original_scope, callable_names: OnceLock::new(), classifier_names: OnceLock::new() });
        ORIGINAL_SCOPES.write().insert(scope_addr(s), original_scope);
        s
    })
}

/// `(originScope as? FirUnstableSmartcastTypeScope)?.isSymbolFromUnstableSmartcast(symbol)`.
/// A synthetic property is from the unstable smart cast when its getter is (`Synthetics.kt`).
pub fn is_symbol_from_unstable_smartcast(scope: ScopeRef, symbol: CallableSymbol) -> bool {
    let Some(original) = ORIGINAL_SCOPES.read().get(&scope_addr(scope)).copied() else { return false };
    let (symbol, functions) = match symbol.kind() {
        CallableKind::SyntheticProperty => match symbol.data().accessors.get().and_then(|a| a.getter) {
            Some(getter) => (getter, true),
            None => return false,
        },
        CallableKind::Function => (symbol, true),
        _ => (symbol, false),
    };
    let mut in_original = false;
    let mut find = |s: CallableSymbol| in_original |= s == symbol;
    if functions {
        original.process_functions_by_name(symbol.name(), &mut find);
    } else {
        original.process_properties_by_name(symbol.name(), &mut find);
    }
    !in_original
}

impl UnstableSmartcastTypeScope {
    fn process_composite(&self, name: Name, functions: bool, processor: &mut dyn FnMut(CallableSymbol)) {
        let process = |scope: ScopeRef, p: &mut dyn FnMut(CallableSymbol)| {
            if functions {
                scope.process_functions_by_name(name, p)
            } else {
                scope.process_properties_by_name(name, p)
            }
        };
        let mut unique = FxHashSet::default();
        process(self.original_scope, &mut |s| {
            unique.insert(s);
            processor(s);
        });
        process(self.smartcast_scope, &mut |s| {
            if !unique.contains(&s) {
                processor(s);
            }
        });
    }

    fn process_direct_overridden_with_base_scope(
        &self,
        original_symbol: CallableSymbol,
        functions: bool,
        processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction,
    ) -> ProcessorAction {
        let process = |scope: ScopeRef, p: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction| {
            if functions {
                scope.process_direct_overridden_functions_with_base_scope(original_symbol, p)
            } else {
                scope.process_direct_overridden_properties_with_base_scope(original_symbol, p)
            }
        };
        let mut unique = FxHashSet::default();
        if process(self.original_scope, &mut |s, base| {
            unique.insert(s);
            processor(s, base)
        })
        .stop()
        {
            return ProcessorAction::Stop;
        }
        if process(self.smartcast_scope, &mut |s, base| {
            // Underlying scopes may return the symbol itself until the real overridden one.
            if s == original_symbol || unique.contains(&s) {
                ProcessorAction::Next
            } else {
                processor(s, base)
            }
        })
        .stop()
        {
            return ProcessorAction::Stop;
        }
        ProcessorAction::Next
    }
}

impl FirScope for UnstableSmartcastTypeScope {
    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        self.original_scope.process_classifiers_by_name_with_substitution(name, processor);
        self.smartcast_scope.process_classifiers_by_name_with_substitution(name, processor);
    }

    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.process_composite(name, true, processor);
    }

    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.process_composite(name, false, processor);
    }
}

impl ContainingNamesAwareScope for UnstableSmartcastTypeScope {
    fn callable_names(&self) -> &NameSet {
        self.callable_names
            .get_or_init(|| self.original_scope.callable_names().iter().chain(self.smartcast_scope.callable_names()).copied().collect())
    }

    fn classifier_names(&self) -> &NameSet {
        self.classifier_names
            .get_or_init(|| self.original_scope.classifier_names().iter().chain(self.smartcast_scope.classifier_names()).copied().collect())
    }
}

impl TypeScope for UnstableSmartcastTypeScope {
    fn process_direct_overridden_functions_with_base_scope(&self, function: CallableSymbol, processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        self.process_direct_overridden_with_base_scope(function, true, processor)
    }

    fn process_direct_overridden_properties_with_base_scope(&self, property: CallableSymbol, processor: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        self.process_direct_overridden_with_base_scope(property, false, processor)
    }

    fn describe(&self) -> String {
        format!("UnstableSmartcastTypeScope({}, {})", self.smartcast_scope.describe(), self.original_scope.describe())
    }
}
