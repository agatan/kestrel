//! Integer literal operators: a port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/
//! scopes/impl/{FirIntegerConstantOperatorScope, ConvertibleIntegerOperators}.kt and of
//! compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/calls/overloads/
//! ConeIntegerOperatorConflictResolver.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust.
//!
//! A literal in receiver position has the `ConeIntegerConstantOperatorType`
//! (`integer_literals::create_operator`); its member scope is the scope of `Int`/`UInt` with the
//! convertible operators wrapped to return the operator type.

use std::sync::LazyLock;

use parking_lot::Mutex;
use rustc_hash::FxHashMap;

use ktrs_sema::name::Name;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{CallableData, CallableKind, CallableSymbol, SyntheticKind};
use ktrs_sema::typesystem::integer_literals;
use ktrs_sema::types::{TypeId, TypeKind};

use crate::member_scopes::concurrent::leak;
use crate::member_scopes::copy_type::CallableCopyTypeCalculator;
use crate::member_scopes::{empty_type_scope, ClassifierSymbol, ContainingNamesAwareScope, FirScope, NameSet, ProcessorAction, ScopeRef, ScopeSession, ScopeSubstitutor, TypeScope};

const BINARY: &[&str] = &["plus", "minus", "times", "div", "rem", "and", "or", "xor", "shl", "shr", "ushr"];
const UNARY: &[&str] = &["inv", "unaryPlus", "unaryMinus"];
const BINARY_WITH_SIGNED_ARGUMENT: &[&str] = &["shl", "shr", "ushr"];

/// wrapped → (original, is_unsigned): `originalForWrappedIntegerOperator`.
static WRAPPED: LazyLock<Mutex<FxHashMap<CallableSymbol, (CallableSymbol, bool)>>> = LazyLock::new(Default::default);
static WRAPPERS: LazyLock<Mutex<FxHashMap<(CallableSymbol, bool), CallableSymbol>>> = LazyLock::new(Default::default);
static SCOPES: LazyLock<Mutex<FxHashMap<(usize, bool), ScopeRef>>> = LazyLock::new(Default::default);

/// `originalForWrappedIntegerOperator`.
pub fn original_for_wrapped_integer_operator(s: CallableSymbol) -> Option<CallableSymbol> {
    WRAPPED.lock().get(&s).map(|(o, _)| *o)
}

/// `isWrappedIntegerOperator()`.
pub fn is_wrapped_integer_operator(s: CallableSymbol) -> bool {
    WRAPPED.lock().contains_key(&s)
}

/// `isWrappedIntegerOperatorForUnsignedType()`.
pub fn is_wrapped_integer_operator_for_unsigned_type(s: CallableSymbol) -> bool {
    WRAPPED.lock().get(&s).is_some_and(|(_, u)| *u)
}

/// `scopeSession.getOrBuildScopeForIntegerConstantOperatorType(session, type)`.
pub fn integer_constant_operator_scope(ss: &'static ScopeSession, t: TypeId) -> Option<ScopeRef> {
    let TypeKind::IntegerLiteral { lit, .. } = t.kind() else { return None };
    assert!(lit.is_operator_result, "ILT should not be in receiver position");
    let key = (ss as *const ScopeSession as usize, lit.is_unsigned);
    if let Some(s) = SCOPES.lock().get(&key) {
        return Some(*s);
    }
    let ids = standard_class_ids();
    let base_type = TypeId::class(if lit.is_unsigned { ids.uint } else { ids.int }, smallvec::smallvec![], false);
    let base = ss.type_scope(base_type, CallableCopyTypeCalculator::DoNothing).unwrap_or_else(empty_type_scope);
    let scope: ScopeRef = leak(IntegerConstantOperatorScope { base, is_unsigned: lit.is_unsigned, mapped: Mutex::new(FxHashMap::default()) });
    Some(*SCOPES.lock().entry(key).or_insert(scope))
}

/// `FirIntegerConstantOperatorScope`.
pub struct IntegerConstantOperatorScope {
    base: ScopeRef,
    is_unsigned: bool,
    mapped: Mutex<FxHashMap<Name, Option<CallableSymbol>>>,
}

impl IntegerConstantOperatorScope {
    fn wrap_int_operator(&self, original: CallableSymbol) -> CallableSymbol {
        let key = (original, self.is_unsigned);
        if let Some(w) = WRAPPERS.lock().get(&key) {
            return *w;
        }
        let o = original.data();
        let session = o.origin.session().unwrap_or(ktrs_sema::symbols::SessionId(0));
        let mut d = CallableData::new(CallableKind::Function, o.id, ktrs_sema::symbols::Origin::Synthetic { session, kind: SyntheticKind::Other });
        d.dispatch_class = o.dispatch_class;
        d.dispatch_receiver_type = o.dispatch_receiver_type;
        d.type_parameters = o.type_parameters.clone();
        d.original = Some(original);
        if let Some(st) = o.status.get() {
            d.status.set(*st).expect("fresh");
        }
        if let Some(sig) = o.signature.get() {
            d.signature.set(sig.clone()).expect("fresh");
        }
        d.annotations.set(o.annotations.get().cloned().unwrap_or_default()).expect("fresh");
        d.return_type.set(integer_literals::create_operator(self.is_unsigned, false)).expect("fresh");
        let w = CallableSymbol::alloc(d);
        WRAPPED.lock().insert(w, (original, self.is_unsigned));
        *WRAPPERS.lock().entry(key).or_insert(w)
    }
}

impl FirScope for IntegerConstantOperatorScope {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        let n = name.as_str();
        let is_unary = !self.is_unsigned && UNARY.contains(&n);
        let is_binary = BINARY.contains(&n);
        if !is_unary && !is_binary {
            return self.base.process_functions_by_name(name, processor);
        }
        let requires_unsigned_operand = self.is_unsigned && !BINARY_WITH_SIGNED_ARGUMENT.contains(&n);
        let cached = self.mapped.lock().get(&name).copied();
        let wrapped = match cached {
            Some(w) => w,
            None => {
                let mut all = Vec::new();
                self.base.process_functions_by_name(name, &mut |f| all.push(f));
                let ids = standard_class_ids();
                let chosen = all.into_iter().find(|f| {
                    if is_unary {
                        return true;
                    }
                    let ty = crate::calls::symbol_utils::signature(*f).value_parameters.first().map(|p| p.ty);
                    let want = if requires_unsigned_operand { ids.uint } else { ids.int };
                    ty.and_then(|t| t.class_id()) == Some(want) && ty.is_some_and(|t| !t.is_marked_nullable())
                });
                let w = chosen.map(|f| self.wrap_int_operator(f));
                self.mapped.lock().insert(name, w);
                w
            }
        };
        if let Some(w) = wrapped {
            processor(w);
        }
        self.base.process_functions_by_name(name, processor);
    }
    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.base.process_properties_by_name(name, processor);
    }
    fn process_declared_constructors(&self, processor: &mut dyn FnMut(CallableSymbol)) {
        self.base.process_declared_constructors(processor);
    }
    fn process_classifiers_by_name_with_substitution(&self, _name: Name, _processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {}
    fn may_contain_name(&self, name: Name) -> bool {
        self.base.may_contain_name(name)
    }
}

impl ContainingNamesAwareScope for IntegerConstantOperatorScope {
    fn callable_names(&self) -> &NameSet {
        self.base.callable_names()
    }
    fn classifier_names(&self) -> &NameSet {
        crate::member_scopes::declared::empty_names()
    }
}

impl TypeScope for IntegerConstantOperatorScope {
    fn process_direct_overridden_functions_with_base_scope(&self, _: CallableSymbol, _: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        ProcessorAction::None
    }
    fn process_direct_overridden_properties_with_base_scope(&self, _: CallableSymbol, _: &mut dyn FnMut(CallableSymbol, ScopeRef) -> ProcessorAction) -> ProcessorAction {
        ProcessorAction::None
    }
    fn describe(&self) -> String {
        format!("IntegerConstantOperatorScope(unsigned = {})", self.is_unsigned)
    }
}
