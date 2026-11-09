//! The tower data context of body resolution: implicit receivers, context parameters, local
//! scopes and the non-local scopes visible at a point of a body.
//!
//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/declarations/ImplicitReceiverUtils.kt
//! (`FirTowerDataContext`, `FirTowerDataElement`, `TowerElementsForClass`,
//! `collectTowerDataElementsForClass`), .../fir/resolve/calls/FirReceivers.kt (`ReceiverValue`,
//! `ImplicitReceiverValue` and subclasses), .../fir/resolve/ImplicitValue.kt (`ImplicitValue`,
//! `ImplicitContextParameterValue`), .../fir/resolve/ImplicitValueStorage.kt and
//! .../fir/scopes/impl/FirLocalScope.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust.
//!
//! # Representation
//!
//! Upstream uses persistent collections so that snapshots (`createSnapshot`, saved contexts of
//! postponed lambdas) are cheap. Here the context is a value type over `Rc`-shared vectors: the
//! `add_*` methods return a new context (copy-on-write of a few pointers), and the context is
//! cloned in O(1) for snapshots. Body resolution owns the "current" context and pushes/pops by
//! replacing it (`BodyResolveContext.withTowerDataContext`).
//!
//! Implicit values are shared (`Rc`) and their type is mutable (`Cell`) so that DFA can apply
//! smart casts to them (`replaceImplicitValueType`), exactly like the mutable `ImplicitValue`
//! objects upstream; `create_snapshot(keep_mutable = false)` freezes copies.

use std::cell::{Cell, OnceCell};
use std::rc::Rc;

use ktrs_sema::hir::Source;
use ktrs_sema::name::Name;
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol};
use ktrs_sema::types::TypeId;

use crate::member_scopes::copy_type::CallableCopyTypeCalculator;
use crate::member_scopes::{NamesAwareRef, ScopeRef, ScopeSession};
use crate::scopes::Scope;

// ----------------------------------------------------------------------------- implicit values

/// The symbol an implicit value is bound to (`FirThisOwnerSymbol` / context parameter symbol).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ImplicitBoundSymbol {
    /// `ImplicitDispatchReceiverValue` / `InaccessibleImplicitReceiverValue`: the class.
    Class(ClassSymbol),
    /// `ImplicitExtensionReceiverValue`: the receiver parameter of `owner` (a function, property,
    /// accessor or anonymous function).
    ExtensionReceiver(CallableSymbol),
    /// `ImplicitContextParameterValue`: a context parameter of `owner`.
    ContextParameter { parameter: CallableSymbol, owner: CallableSymbol },
}

impl ImplicitBoundSymbol {
    /// `containingDeclarationIfParameter()`.
    pub fn containing_declaration_if_parameter(self) -> ImplicitOwner {
        match self {
            ImplicitBoundSymbol::Class(c) => ImplicitOwner::Class(c),
            ImplicitBoundSymbol::ExtensionReceiver(owner) | ImplicitBoundSymbol::ContextParameter { owner, .. } => ImplicitOwner::Callable(owner),
        }
    }

    /// `ImplicitReceiverValue.referencedMemberSymbol`.
    pub fn referenced_member_symbol(self) -> ImplicitOwner {
        self.containing_declaration_if_parameter()
    }
}

/// A declaration that introduces implicit values.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ImplicitOwner {
    Class(ClassSymbol),
    Callable(CallableSymbol),
}

/// `InaccessibleReceiverKind`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum InaccessibleReceiverKind {
    /// `SecondaryConstructor`: `this` in secondary constructor parameter defaults and delegated
    /// calls while ImprovedResolutionInSecondaryConstructors is disabled. It produces applicable
    /// candidates (kotlinc reports INSTANCE_ACCESS_BEFORE_SUPER_CALL in a checker).
    SecondaryConstructor,
    /// `OuterClassOfNonInner`.
    OuterClassOfNonInner,
    /// `ClassHeader`: `this` in a class header (supertype calls, primary constructor defaults).
    /// Unlabeled `this` skips it, so in an anonymous object's supertype call it is the
    /// enclosing receiver.
    ClassHeader,
}

impl InaccessibleReceiverKind {
    /// `producesApplicableCandidate`.
    pub fn produces_applicable_candidate(self) -> bool {
        match self {
            InaccessibleReceiverKind::SecondaryConstructor => true,
            InaccessibleReceiverKind::OuterClassOfNonInner | InaccessibleReceiverKind::ClassHeader => false,
        }
    }
}

/// The `ImplicitValue` subclasses.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ImplicitValueKind {
    /// `ImplicitDispatchReceiverValue`.
    DispatchReceiver,
    /// `ImplicitExtensionReceiverValue`.
    ExtensionReceiver,
    /// `InaccessibleImplicitReceiverValue`.
    Inaccessible(InaccessibleReceiverKind),
    /// `ImplicitReceiverValueForScriptOrSnippet`.
    ScriptOrSnippet,
    /// `ImplicitContextParameterValue`.
    ContextParameter,
}

/// `ImplicitValue` (`ImplicitReceiverValue` for every kind but `ContextParameter`).
pub struct ImplicitValue {
    pub kind: ImplicitValueKind,
    pub bound_symbol: ImplicitBoundSymbol,
    original_type: TypeId,
    ty: Cell<TypeId>,
    mutable: bool,
    /// `receiverExpression.source`: the source of the declaration that introduced the value
    /// (`ImplicitThisReceiverExpression` fake source).
    pub source: Source,
    /// `implicitScope` for receivers (lazy, reset on smart casts).
    scope: OnceCell<Option<ScopeRef>>,
}

pub type ImplicitValueRef = Rc<ImplicitValue>;

impl ImplicitValue {
    fn new(kind: ImplicitValueKind, bound_symbol: ImplicitBoundSymbol, ty: TypeId, source: Source) -> ImplicitValueRef {
        Rc::new(ImplicitValue { kind, bound_symbol, original_type: ty, ty: Cell::new(ty), mutable: true, source, scope: OnceCell::new() })
    }

    /// `ImplicitDispatchReceiverValue(boundSymbol, type)`.
    pub fn dispatch_receiver(class: ClassSymbol, ty: TypeId, source: Source) -> ImplicitValueRef {
        Self::new(ImplicitValueKind::DispatchReceiver, ImplicitBoundSymbol::Class(class), ty, source)
    }

    /// `ImplicitExtensionReceiverValue(receiverParameterSymbol, type)`.
    pub fn extension_receiver(owner: CallableSymbol, ty: TypeId, source: Source) -> ImplicitValueRef {
        Self::new(ImplicitValueKind::ExtensionReceiver, ImplicitBoundSymbol::ExtensionReceiver(owner), ty, source)
    }

    /// `InaccessibleImplicitReceiverValue(boundSymbol, type, kind)`.
    pub fn inaccessible(class: ClassSymbol, ty: TypeId, kind: InaccessibleReceiverKind, source: Source) -> ImplicitValueRef {
        Self::new(ImplicitValueKind::Inaccessible(kind), ImplicitBoundSymbol::Class(class), ty, source)
    }

    /// `ImplicitContextParameterValue(parameterSymbol, type)`.
    pub fn context_parameter(parameter: CallableSymbol, owner: CallableSymbol, ty: TypeId, source: Source) -> ImplicitValueRef {
        Self::new(ImplicitValueKind::ContextParameter, ImplicitBoundSymbol::ContextParameter { parameter, owner }, ty, source)
    }

    /// `type` (possibly smart cast).
    #[inline]
    pub fn ty(&self) -> TypeId {
        self.ty.get()
    }

    /// `originalType`.
    #[inline]
    pub fn original_type(&self) -> TypeId {
        self.original_type
    }

    #[inline]
    pub fn is_receiver(&self) -> bool {
        self.kind != ImplicitValueKind::ContextParameter
    }

    /// `ImplicitReceiverValue.producesInapplicableCandidate()`.
    pub fn produces_inapplicable_candidate(&self) -> bool {
        matches!(self.kind, ImplicitValueKind::Inaccessible(k) if !k.produces_applicable_candidate())
    }

    /// `isInaccessibleAndInapplicable` of the receiver expression.
    pub fn is_inaccessible(&self) -> bool {
        matches!(self.kind, ImplicitValueKind::Inaccessible(_))
    }

    /// `updateTypeFromSmartcast(type)` (`ImplicitValueStorage.replaceImplicitValueType`).
    pub fn update_type_from_smartcast(&self, ty: TypeId) {
        assert!(self.mutable, "Cannot update the type of an immutable implicit value snapshot");
        if self.ty.get() == ty {
            return;
        }
        self.ty.set(ty);
        // `lazyImplicitScope = lazy { type.scope(...) }`: `OnceCell` cannot be reset through
        // `&self`, so smart-cast types are looked up through `implicit_scope` without caching.
    }

    /// `implicitScope`: `type.scope(DoNothing, STATUS)`.
    pub fn implicit_scope(&self, ss: &'static ScopeSession) -> Option<ScopeRef> {
        if self.ty.get() != self.original_type {
            return ss.type_scope(self.ty.get(), CallableCopyTypeCalculator::DoNothing);
        }
        *self.scope.get_or_init(|| ss.type_scope(self.original_type, CallableCopyTypeCalculator::DoNothing))
    }

    /// `createSnapshot(keepMutable)`.
    pub fn create_snapshot(&self, keep_mutable: bool) -> ImplicitValueRef {
        Rc::new(ImplicitValue {
            kind: self.kind,
            bound_symbol: self.bound_symbol,
            original_type: self.original_type,
            ty: Cell::new(self.ty.get()),
            mutable: keep_mutable,
            source: self.source,
            scope: OnceCell::new(),
        })
    }
}

impl std::fmt::Debug for ImplicitValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}({:?}: {:?})", self.kind, self.bound_symbol, self.ty.get())
    }
}

// ----------------------------------------------------------------------------- local scope

/// `FirLocalScope`: local variables, functions and classes declared so far in a block.
#[derive(Clone, Default, Debug)]
pub struct FirLocalScope {
    /// `properties` (last declaration of a name wins, like `PersistentMap.putting`).
    properties: Rc<Vec<(Name, CallableSymbol)>>,
    /// `functions` (multimap in declaration order).
    functions: Rc<Vec<(Name, CallableSymbol)>>,
    class_like_symbols: Rc<Vec<(Name, ClassSymbol)>>,
}

impl FirLocalScope {
    pub fn new() -> FirLocalScope {
        FirLocalScope::default()
    }

    fn put<T: Copy>(list: &Rc<Vec<(Name, T)>>, name: Name, value: T, replace: bool) -> Rc<Vec<(Name, T)>> {
        let mut v: Vec<(Name, T)> = (**list).clone();
        if replace {
            v.retain(|(n, _)| *n != name);
        }
        v.push((name, value));
        Rc::new(v)
    }

    /// `storeClassOrTypeAlias`.
    pub fn store_class_or_type_alias(&self, name: Name, symbol: ClassSymbol) -> FirLocalScope {
        FirLocalScope { class_like_symbols: Self::put(&self.class_like_symbols, name, symbol, true), ..self.clone() }
    }

    /// `storeFunction`.
    pub fn store_function(&self, name: Name, symbol: CallableSymbol) -> FirLocalScope {
        FirLocalScope { functions: Self::put(&self.functions, name, symbol, false), ..self.clone() }
    }

    /// `storeVariable`.
    pub fn store_variable(&self, name: Name, symbol: CallableSymbol) -> FirLocalScope {
        FirLocalScope { properties: Self::put(&self.properties, name, symbol, true), ..self.clone() }
    }

    /// `storeBackingField`: the backing field of `property` under the name `field`.
    pub fn store_backing_field(&self, backing_field: CallableSymbol) -> FirLocalScope {
        self.store_variable(ktrs_sema::name::Name::identifier("field"), backing_field)
    }

    pub fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        for (n, f) in self.functions.iter() {
            if *n == name {
                processor(*f);
            }
        }
    }

    pub fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        if let Some((_, p)) = self.properties.iter().find(|(n, _)| *n == name) {
            processor(*p);
        }
    }

    pub fn process_classifiers_by_name(&self, name: Name, processor: &mut dyn FnMut(ClassSymbol)) {
        if let Some((_, c)) = self.class_like_symbols.iter().find(|(n, _)| *n == name) {
            processor(*c);
        }
    }

    /// The local classes and type aliases (for type resolution in bodies).
    pub fn classifiers(&self) -> &[(Name, ClassSymbol)] {
        &self.class_like_symbols
    }

    pub fn may_contain_name(&self, name: Name) -> bool {
        self.properties.iter().any(|(n, _)| *n == name) || self.functions.iter().any(|(n, _)| *n == name) || self.class_like_symbols.iter().any(|(n, _)| *n == name)
    }

    fn same(&self, other: &FirLocalScope) -> bool {
        Rc::ptr_eq(&self.properties, &other.properties) && Rc::ptr_eq(&self.functions, &other.functions) && Rc::ptr_eq(&self.class_like_symbols, &other.class_like_symbols)
    }
}

// ----------------------------------------------------------------------------- scopes

/// A `FirScope` in a tower data element.
#[derive(Clone)]
pub enum TowerScope {
    /// Importing, package member, nested classifier and type parameter scopes (`scopes::Scope`).
    Classifier(Scope),
    /// `FirLocalScope`.
    Local(FirLocalScope),
    /// Static and nested classifier scopes of classes, companion static scopes (member scopes
    /// implementing `FirContainingNamesAwareScope`).
    Member(NamesAwareRef),
}

impl std::fmt::Debug for TowerScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TowerScope::Classifier(_) => write!(f, "ClassifierScope"),
            TowerScope::Local(l) => write!(f, "{l:?}"),
            TowerScope::Member(_) => write!(f, "MemberScope"),
        }
    }
}

// ----------------------------------------------------------------------------- elements

/// `FirTowerDataElement`: exactly one of a scope (possibly with a static scope owner), an
/// implicit receiver or a context parameter group.
#[derive(Clone, Debug)]
pub struct FirTowerDataElement {
    pub scope: Option<TowerScope>,
    pub implicit_receiver: Option<ImplicitValueRef>,
    pub context_parameter_group: Option<Rc<[ImplicitValueRef]>>,
    pub static_scope_owner_symbol: Option<ClassSymbol>,
    pub is_local: bool,
    pub is_allowed_as_companion_extension_receiver: bool,
}

impl FirTowerDataElement {
    /// `FirScope.asTowerDataElement(isLocal)`.
    pub fn of_scope(scope: TowerScope, is_local: bool) -> FirTowerDataElement {
        FirTowerDataElement {
            scope: Some(scope),
            implicit_receiver: None,
            context_parameter_group: None,
            static_scope_owner_symbol: None,
            is_local,
            is_allowed_as_companion_extension_receiver: true,
        }
    }

    /// `ImplicitReceiverValue.asTowerDataElement()`.
    pub fn of_receiver(receiver: ImplicitValueRef) -> FirTowerDataElement {
        FirTowerDataElement {
            scope: None,
            implicit_receiver: Some(receiver),
            context_parameter_group: None,
            static_scope_owner_symbol: None,
            is_local: false,
            is_allowed_as_companion_extension_receiver: true,
        }
    }

    /// `FirScope.asTowerDataElementForStaticScopeLinking(staticScopeOwnerSymbol)`.
    pub fn for_static_scope_linking(scope: TowerScope, owner: Option<ClassSymbol>) -> FirTowerDataElement {
        FirTowerDataElement {
            scope: Some(scope),
            implicit_receiver: None,
            context_parameter_group: None,
            static_scope_owner_symbol: owner,
            is_local: false,
            is_allowed_as_companion_extension_receiver: false,
        }
    }

    /// `FirRegularClassSymbol.asTowerDataElementForStaticScope(scope)`.
    pub fn for_static_scope(owner: ClassSymbol, scope: Option<TowerScope>) -> FirTowerDataElement {
        FirTowerDataElement {
            scope,
            implicit_receiver: None,
            context_parameter_group: None,
            static_scope_owner_symbol: Some(owner),
            is_local: false,
            is_allowed_as_companion_extension_receiver: true,
        }
    }

    fn create_snapshot(&self, keep_mutable: bool, mapper: &mut ImplicitValueMapper) -> FirTowerDataElement {
        FirTowerDataElement {
            scope: self.scope.clone(),
            implicit_receiver: self.implicit_receiver.as_ref().map(|r| mapper.map(r, keep_mutable)),
            context_parameter_group: self.context_parameter_group.as_ref().map(|g| g.iter().map(|v| mapper.map(v, keep_mutable)).collect()),
            static_scope_owner_symbol: self.static_scope_owner_symbol,
            is_local: self.is_local,
            is_allowed_as_companion_extension_receiver: self.is_allowed_as_companion_extension_receiver,
        }
    }
}

/// Maps implicit values to their snapshots once (`implicitValueCache`).
struct ImplicitValueMapper {
    cache: Vec<(ImplicitValueRef, ImplicitValueRef)>,
}

impl ImplicitValueMapper {
    fn map(&mut self, value: &ImplicitValueRef, keep_mutable: bool) -> ImplicitValueRef {
        if let Some((_, s)) = self.cache.iter().find(|(o, _)| Rc::ptr_eq(o, value)) {
            return s.clone();
        }
        let s = value.create_snapshot(keep_mutable);
        self.cache.push((value.clone(), s.clone()));
        s
    }
}

/// `TowerElementsForClass` (built by body resolution from `collectTowerDataElementsForClass`).
pub struct TowerElementsForClass {
    pub this_receiver: ImplicitValueRef,
    pub static_scope: Option<TowerScope>,
    pub static_scope_owner_symbol: Option<ClassSymbol>,
    pub companion_receiver: Option<ImplicitValueRef>,
    pub companion_static_scope: Option<TowerScope>,
    /// Ordered from inner scopes to outer scopes.
    pub super_classes_statics_and_companion_receivers: Vec<FirTowerDataElement>,
}

impl TowerElementsForClass {
    pub fn has_static_scope_or_owner_symbol(&self) -> bool {
        self.static_scope.is_some() || self.static_scope_owner_symbol.is_some()
    }
}

// ----------------------------------------------------------------------------- context

/// `ImplicitValueStorage`.
#[derive(Clone, Default, Debug)]
pub struct ImplicitValueStorage {
    implicit_receiver_stack: Rc<Vec<ImplicitValueRef>>,
    implicit_receivers_by_label: Rc<Vec<(Name, ImplicitValueRef)>>,
    /// `implicitValuesBySymbol` (insertion order; a symbol re-added replaces its value in place,
    /// like `PersistentMap.putting`).
    implicit_values: Rc<Vec<ImplicitValueRef>>,
}

impl ImplicitValueStorage {
    /// `implicitReceivers` (outermost first).
    pub fn implicit_receivers(&self) -> &[ImplicitValueRef] {
        &self.implicit_receiver_stack
    }

    /// `implicitValues`: receivers and context parameters, outermost first.
    pub fn implicit_values(&self) -> &[ImplicitValueRef] {
        &self.implicit_values
    }

    fn put_value(values: &Rc<Vec<ImplicitValueRef>>, value: &ImplicitValueRef) -> Rc<Vec<ImplicitValueRef>> {
        let mut v = (**values).clone();
        match v.iter().position(|x| x.bound_symbol == value.bound_symbol) {
            Some(i) => v[i] = value.clone(),
            None => v.push(value.clone()),
        }
        Rc::new(v)
    }

    /// `addImplicitReceiver(name, value)`.
    pub fn add_implicit_receiver(&self, name: Option<Name>, value: ImplicitValueRef) -> ImplicitValueStorage {
        let mut stack = (*self.implicit_receiver_stack).clone();
        stack.push(value.clone());
        let by_label = match name {
            Some(n) => {
                let mut l = (*self.implicit_receivers_by_label).clone();
                if !l.iter().any(|(ln, v)| *ln == n && Rc::ptr_eq(v, &value)) {
                    l.push((n, value.clone()));
                }
                Rc::new(l)
            }
            None => self.implicit_receivers_by_label.clone(),
        };
        ImplicitValueStorage { implicit_receiver_stack: Rc::new(stack), implicit_receivers_by_label: by_label, implicit_values: Self::put_value(&self.implicit_values, &value) }
    }

    /// `addAllContexts(contextParameters)`.
    pub fn add_all_contexts(&self, context_parameters: &[ImplicitValueRef]) -> ImplicitValueStorage {
        if context_parameters.is_empty() {
            return self.clone();
        }
        let mut values = self.implicit_values.clone();
        for c in context_parameters {
            values = Self::put_value(&values, c);
        }
        ImplicitValueStorage { implicit_values: values, ..self.clone() }
    }

    /// `get(name)`: receivers for `this@name` (`None`: the last receiver).
    pub fn get(&self, name: Option<Name>) -> Vec<ImplicitValueRef> {
        match name {
            None => {
                let last = self.implicit_receiver_stack.iter().rev().find(|r| !r.produces_inapplicable_candidate()).or_else(|| self.implicit_receiver_stack.last());
                last.cloned().into_iter().collect()
            }
            Some(n) => {
                let all: Vec<ImplicitValueRef> = self.implicit_receivers_by_label.iter().filter(|(l, _)| *l == n).map(|(_, v)| v.clone()).collect();
                let applicable: Vec<ImplicitValueRef> = all.iter().filter(|v| !v.produces_inapplicable_candidate()).cloned().collect();
                if applicable.is_empty() {
                    all
                } else {
                    applicable
                }
            }
        }
    }

    /// `lastDispatchReceiver()`.
    pub fn last_dispatch_receiver(&self) -> Option<ImplicitValueRef> {
        self.implicit_receiver_stack.iter().rev().find(|r| r.kind == ImplicitValueKind::DispatchReceiver).cloned()
    }

    /// `replaceImplicitValueType(symbol, type)`.
    pub fn replace_implicit_value_type(&self, symbol: ImplicitBoundSymbol, ty: TypeId) {
        let value = self.implicit_values.iter().find(|v| v.bound_symbol == symbol).unwrap_or_else(|| panic!("No implicit value for {symbol:?}"));
        value.update_type_from_smartcast(ty);
    }

    fn create_snapshot(&self, keep_mutable: bool, mapper: &mut ImplicitValueMapper) -> ImplicitValueStorage {
        ImplicitValueStorage {
            implicit_receiver_stack: Rc::new(self.implicit_receiver_stack.iter().map(|v| mapper.map(v, keep_mutable)).collect()),
            implicit_receivers_by_label: Rc::new(self.implicit_receivers_by_label.iter().map(|(n, v)| (*n, mapper.map(v, keep_mutable))).collect()),
            implicit_values: Rc::new(self.implicit_values.iter().map(|v| mapper.map(v, keep_mutable)).collect()),
        }
    }
}

/// `LocalVariableScopeStorage` (CacheLocalVariableScopes): the member scopes of local variable
/// receivers, reused per (data flow variable, type), so that `a.set(0, a.get(0))` on
/// `a: Array<*>` captures the star projection once. Every `addLocalVariable` starts an empty
/// cache for its symbol; contexts derived from it (snapshots of lambdas) share that cache.
#[derive(Clone, Default)]
pub struct LocalVariableScopeStorage {
    variables: Rc<Vec<(CallableSymbol, Rc<LocalVariableScopes>)>>,
}

type LocalVariableScopes = std::cell::RefCell<rustc_hash::FxHashMap<(crate::dfa::variables::DataFlowVariable, ktrs_sema::types::TypeId), Option<crate::member_scopes::ScopeRef>>>;

impl std::fmt::Debug for LocalVariableScopeStorage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LocalVariableScopeStorage({} variables)", self.variables.len())
    }
}

impl LocalVariableScopeStorage {
    /// `addLocalVariable(symbol)`.
    fn add_local_variable(&self, symbol: CallableSymbol) -> LocalVariableScopeStorage {
        LocalVariableScopeStorage { variables: adding(&self.variables, [(symbol, Rc::default())]) }
    }

    /// `getScope(receiverValue, getDataFlowVariable)`: `compute` (`receiverValue.scope()`) unless
    /// the receiver is a stored local variable with a data flow variable.
    pub fn get_scope(
        &self,
        symbol: Option<CallableSymbol>,
        variable: impl FnOnce() -> Option<crate::dfa::variables::DataFlowVariable>,
        ty: ktrs_sema::types::TypeId,
        compute: impl FnOnce() -> Option<crate::member_scopes::ScopeRef>,
    ) -> Option<crate::member_scopes::ScopeRef> {
        let Some(scopes) = symbol.and_then(|s| self.variables.iter().rev().find(|(v, _)| *v == s)) else { return compute() };
        let Some(variable) = variable() else { return compute() };
        let key = (variable, ty);
        if let Some(scope) = scopes.1.borrow().get(&key) {
            return *scope;
        }
        let scope = compute();
        scopes.1.borrow_mut().insert(key, scope);
        scope
    }
}

/// `FirTowerDataContext`.
#[derive(Clone, Default, Debug)]
pub struct FirTowerDataContext {
    tower_data_elements: Rc<Vec<FirTowerDataElement>>,
    pub implicit_value_storage: ImplicitValueStorage,
    classes_under_initialization: Rc<Vec<ClassSymbol>>,
    local_scopes: Rc<Vec<FirLocalScope>>,
    non_local_tower_data_elements: Rc<Vec<FirTowerDataElement>>,
    pub local_variable_scope_storage: LocalVariableScopeStorage,
}

fn adding<T: Clone>(v: &Rc<Vec<T>>, items: impl IntoIterator<Item = T>) -> Rc<Vec<T>> {
    let mut n = (**v).clone();
    n.extend(items);
    Rc::new(n)
}

impl FirTowerDataContext {
    pub fn new() -> FirTowerDataContext {
        FirTowerDataContext::default()
    }

    /// `towerDataElements` (outermost first).
    pub fn tower_data_elements(&self) -> &[FirTowerDataElement] {
        &self.tower_data_elements
    }

    /// `nonLocalTowerDataElements`.
    pub fn non_local_tower_data_elements(&self) -> &[FirTowerDataElement] {
        &self.non_local_tower_data_elements
    }

    /// [`Self::non_local_tower_data_elements`] as the shared list (no copy).
    pub fn shared_non_local_tower_data_elements(&self) -> &Rc<Vec<FirTowerDataElement>> {
        &self.non_local_tower_data_elements
    }

    /// `localScopes`.
    pub fn local_scopes(&self) -> &[FirLocalScope] {
        &self.local_scopes
    }

    /// `classesUnderInitialization`.
    pub fn classes_under_initialization(&self) -> &[ClassSymbol] {
        &self.classes_under_initialization
    }

    /// `implicitReceiverStack` (`implicitValueStorage.implicitReceivers`).
    pub fn implicit_receivers(&self) -> &[ImplicitValueRef] {
        self.implicit_value_storage.implicit_receivers()
    }

    fn index_of_last_local_scope(&self, scope: &FirLocalScope) -> usize {
        self.tower_data_elements
            .iter()
            .rposition(|e| matches!(&e.scope, Some(TowerScope::Local(s)) if s.same(scope)))
            .expect("local scope in tower data elements")
    }

    fn replace_last_local_scope(&self, new_last_scope: FirLocalScope) -> FirTowerDataContext {
        let old_last_scope = self.local_scopes.last().expect("local scope");
        let index = self.index_of_last_local_scope(old_last_scope);
        let mut elements = (*self.tower_data_elements).clone();
        elements[index] = FirTowerDataElement::of_scope(TowerScope::Local(new_last_scope.clone()), true);
        let mut locals = (*self.local_scopes).clone();
        let last = locals.len() - 1;
        locals[last] = new_last_scope;
        FirTowerDataContext { tower_data_elements: Rc::new(elements), local_scopes: Rc::new(locals), ..self.clone() }
    }

    /// `addLocalVariable(variable)`.
    pub fn add_local_variable(&self, name: Name, symbol: CallableSymbol) -> FirTowerDataContext {
        let Some(old_last_scope) = self.local_scopes.last() else { return self.clone() };
        let new_last_scope = old_last_scope.store_variable(name, symbol);
        FirTowerDataContext { local_variable_scope_storage: self.local_variable_scope_storage.add_local_variable(symbol), ..self.replace_last_local_scope(new_last_scope) }
    }

    /// `setLastLocalScope(newLastScope)`.
    pub fn set_last_local_scope(&self, new_last_scope: FirLocalScope) -> FirTowerDataContext {
        self.replace_last_local_scope(new_last_scope)
    }

    /// `addNonLocalTowerDataElements(newElements)`.
    pub fn add_non_local_tower_data_elements(&self, new_elements: &[FirTowerDataElement]) -> FirTowerDataContext {
        let mut storage = self.implicit_value_storage.clone();
        for e in new_elements {
            if let Some(r) = &e.implicit_receiver {
                storage = storage.add_implicit_receiver(None, r.clone());
            }
        }
        for e in new_elements {
            if let Some(g) = &e.context_parameter_group {
                storage = storage.add_all_contexts(g);
            }
        }
        FirTowerDataContext {
            tower_data_elements: adding(&self.tower_data_elements, new_elements.iter().cloned()),
            implicit_value_storage: storage,
            non_local_tower_data_elements: adding(&self.non_local_tower_data_elements, new_elements.iter().cloned()),
            ..self.clone()
        }
    }

    /// `addLocalScope(localScope)`.
    pub fn add_local_scope(&self, local_scope: FirLocalScope) -> FirTowerDataContext {
        FirTowerDataContext {
            tower_data_elements: adding(&self.tower_data_elements, [FirTowerDataElement::of_scope(TowerScope::Local(local_scope.clone()), true)]),
            local_scopes: adding(&self.local_scopes, [local_scope]),
            ..self.clone()
        }
    }

    /// `addReceiver(name, implicitReceiverValue)`.
    pub fn add_receiver(&self, name: Option<Name>, receiver: ImplicitValueRef) -> FirTowerDataContext {
        let element = FirTowerDataElement::of_receiver(receiver.clone());
        FirTowerDataContext {
            tower_data_elements: adding(&self.tower_data_elements, [element.clone()]),
            implicit_value_storage: self.implicit_value_storage.add_implicit_receiver(name, receiver),
            non_local_tower_data_elements: adding(&self.non_local_tower_data_elements, [element]),
            ..self.clone()
        }
    }

    /// `addReceiverIfNotNull`.
    pub fn add_receiver_if_not_null(&self, name: Option<Name>, receiver: Option<ImplicitValueRef>) -> FirTowerDataContext {
        match receiver {
            Some(r) => self.add_receiver(name, r),
            None => self.clone(),
        }
    }

    /// `addContextGroups(contextParameterGroup)`.
    pub fn add_context_groups(&self, group: Vec<ImplicitValueRef>) -> FirTowerDataContext {
        if group.is_empty() {
            return self.clone();
        }
        let storage = self.implicit_value_storage.add_all_contexts(&group);
        let element = FirTowerDataElement {
            scope: None,
            implicit_receiver: None,
            context_parameter_group: Some(group.into()),
            static_scope_owner_symbol: None,
            is_local: false,
            is_allowed_as_companion_extension_receiver: true,
        };
        FirTowerDataContext {
            tower_data_elements: adding(&self.tower_data_elements, [element.clone()]),
            implicit_value_storage: storage,
            non_local_tower_data_elements: adding(&self.non_local_tower_data_elements, [element]),
            ..self.clone()
        }
    }

    /// `addAnonymousInitializer(anonymousInitializer)`: `class` is its containing class.
    pub fn add_anonymous_initializer(&self, class: ClassSymbol) -> FirTowerDataContext {
        FirTowerDataContext { classes_under_initialization: adding(&self.classes_under_initialization, [class]), ..self.clone() }
    }

    /// `addNonLocalScopeIfNotNull`.
    pub fn add_non_local_scope_if_not_null(&self, scope: Option<TowerScope>) -> FirTowerDataContext {
        match scope {
            Some(s) => self.add_non_local_scope(s),
            None => self.clone(),
        }
    }

    /// `addNonLocalScope(scope)`.
    pub fn add_non_local_scope(&self, scope: TowerScope) -> FirTowerDataContext {
        self.add_non_local_scope_elements(vec![FirTowerDataElement::of_scope(scope, false)])
    }

    fn add_non_local_scope_elements(&self, elements: Vec<FirTowerDataElement>) -> FirTowerDataContext {
        FirTowerDataContext {
            tower_data_elements: adding(&self.tower_data_elements, elements.iter().cloned()),
            non_local_tower_data_elements: adding(&self.non_local_tower_data_elements, elements),
            ..self.clone()
        }
    }

    /// `addCompanionAndStaticScopes(towerElementsForClass)`.
    pub fn add_companion_and_static_scopes(&self, t: &TowerElementsForClass) -> FirTowerDataContext {
        let for_static = || FirTowerDataElement {
            scope: t.static_scope.clone(),
            implicit_receiver: None,
            context_parameter_group: None,
            static_scope_owner_symbol: t.static_scope_owner_symbol,
            is_local: false,
            is_allowed_as_companion_extension_receiver: true,
        };
        match &t.companion_static_scope {
            Some(companion_static) => {
                if t.has_static_scope_or_owner_symbol() {
                    self.add_non_local_scope_elements(vec![FirTowerDataElement::of_scope(companion_static.clone(), false), for_static()])
                } else {
                    self.add_non_local_scope(companion_static.clone())
                }
            }
            None if t.has_static_scope_or_owner_symbol() => self.add_non_local_scope_elements(vec![for_static()]),
            None => self.clone(),
        }
    }

    /// `createSnapshot(keepMutable)`.
    pub fn create_snapshot(&self, keep_mutable: bool) -> FirTowerDataContext {
        let mut mapper = ImplicitValueMapper { cache: Vec::new() };
        FirTowerDataContext {
            tower_data_elements: Rc::new(self.tower_data_elements.iter().map(|e| e.create_snapshot(keep_mutable, &mut mapper)).collect()),
            implicit_value_storage: self.implicit_value_storage.create_snapshot(keep_mutable, &mut mapper),
            classes_under_initialization: self.classes_under_initialization.clone(),
            local_scopes: self.local_scopes.clone(),
            non_local_tower_data_elements: Rc::new(self.non_local_tower_data_elements.iter().map(|e| e.create_snapshot(keep_mutable, &mut mapper)).collect()),
            local_variable_scope_storage: self.local_variable_scope_storage.clone(),
        }
    }

    /// `replaceTowerDataElements(towerDataElements, nonLocalTowerDataElements)`.
    pub fn replace_tower_data_elements(&self, elements: Vec<FirTowerDataElement>, non_local: Vec<FirTowerDataElement>) -> FirTowerDataContext {
        FirTowerDataContext { tower_data_elements: Rc::new(elements), non_local_tower_data_elements: Rc::new(non_local), ..self.clone() }
    }
}
