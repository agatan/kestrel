//! `BodyResolveContext`.
//!
//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/body/resolve/
//! BodyResolveContext.kt, compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/
//! FirRegularTowerDataContexts.kt and `collectTowerDataElementsForClass` of compiler/fir/
//! semantics.api/src/org/jetbrains/kotlin/fir/declarations/ImplicitReceiverUtils.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust. The `with*` functions are
//! methods of [`BodyResolver`] taking the continuation as a closure; the tower data context is
//! a persistent value (see `tower_data`), so "cleanup" restores the saved value.
//!
//! Not ported: scripts, REPL snippets, code fragments, companion blocks, the IDE context
//! collector mode (`isContextCollectorMode` is false).

use rustc_hash::{FxHashMap, FxHashSet};

use ktrs_sema::hir::{ClassKind, DeclId};
use ktrs_sema::name::Name;
use ktrs_sema::symbols::{CallableSymbol, ClassLikeKind, ClassSymbol};
use ktrs_sema::types::{TypeId, TypeParamId};

use crate::dfa::host::DeclKey;
use crate::member_scopes::{ClassifierSymbol, ContainingNamesAwareScope, FirScope, NameSet, NamesAwareRef, ScopeSubstitutor};
use crate::scopes::Scope;
use crate::tower_data::{
    FirLocalScope, FirTowerDataContext, FirTowerDataElement, ImplicitValue, ImplicitValueRef, InaccessibleReceiverKind, TowerElementsForClass, TowerScope,
};

use super::transformer::BodyResolver;

/// `FirTowerDataMode`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TowerDataMode {
    Regular = 0,
    NestedClass = 1,
    CompanionBlock = 2,
    CompanionObject = 3,
    ConstructorHeader = 4,
    EnumEntry = 5,
}

/// `FirRegularTowerDataContexts`.
#[derive(Clone)]
pub struct RegularTowerDataContexts {
    modes: [Option<FirTowerDataContext>; 6],
    pub primary_constructor_pure_parameters_scope: Option<FirLocalScope>,
    pub primary_constructor_all_parameters_scope: Option<FirLocalScope>,
    pub active_mode: TowerDataMode,
}

impl RegularTowerDataContexts {
    pub fn new(regular: FirTowerDataContext) -> RegularTowerDataContexts {
        RegularTowerDataContexts {
            modes: [Some(regular), None, None, None, None, None],
            primary_constructor_pure_parameters_scope: None,
            primary_constructor_all_parameters_scope: None,
            active_mode: TowerDataMode::Regular,
        }
    }

    /// `currentContext`.
    pub fn current(&self) -> Option<&FirTowerDataContext> {
        self.modes[self.active_mode as usize].as_ref()
    }

    /// `replaceCurrentlyActiveContext`.
    pub fn replace_currently_active_context(&self, new_context: FirTowerDataContext) -> RegularTowerDataContexts {
        let mut r = self.clone();
        r.modes[self.active_mode as usize] = Some(new_context);
        r
    }

    /// `replaceTowerDataMode`.
    pub fn replace_tower_data_mode(&self, mode: TowerDataMode) -> RegularTowerDataContexts {
        let mut r = self.clone();
        r.active_mode = mode;
        r
    }

    /// `replaceAndSetActiveRegularContext`.
    pub fn replace_and_set_active_regular_context(&self, new_context: FirTowerDataContext) -> RegularTowerDataContexts {
        let mut r = self.clone();
        r.modes[TowerDataMode::Regular as usize] = Some(new_context);
        r.active_mode = TowerDataMode::Regular;
        r
    }
}

/// An element of `BodyResolveContext.containers`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Container {
    File,
    /// Regular class or anonymous object (`FirClass`).
    Class { symbol: ClassSymbol, decl: DeclKey, is_anonymous_object: bool },
    TypeAlias(DeclKey),
    /// Named function, constructor, property accessor, anonymous function, property, field,
    /// enum entry, value parameter (`FirCallableDeclaration`).
    Callable { symbol: CallableSymbol, decl: DeclKey, kind: CallableContainerKind },
    AnonymousInitializer(DeclKey),
    /// `FirField` (supertype delegation fields `$$delegate_N`, which have no symbol of a class
    /// of the file).
    Field(DeclKey),
    DanglingModifierList(DeclKey),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallableContainerKind {
    Function,
    Constructor,
    PropertyAccessor,
    AnonymousFunction,
    Property,
    Field,
    EnumEntry,
    ValueParameter,
    BackingField,
}

impl Container {
    /// `it is FirTypeParameterRefsOwner && it !is FirAnonymousFunction`.
    pub fn is_type_parameter_owner_for_type_resolution(&self) -> bool {
        match self {
            Container::Class { .. } | Container::TypeAlias(_) => true,
            Container::Callable { kind, .. } => matches!(
                kind,
                CallableContainerKind::Function | CallableContainerKind::Constructor | CallableContainerKind::PropertyAccessor | CallableContainerKind::Property
            ),
            _ => false,
        }
    }
}

/// `BodyResolveContext` (the state; the `with*` functions are on [`BodyResolver`]).
pub struct BodyResolveContext {
    /// `fileImportsScope`.
    pub file_imports_scope: Vec<Scope>,
    pub regular: RegularTowerDataContexts,
    /// `specialTowerDataContexts` of anonymous functions (saved when a lambda is postponed).
    pub anonymous_function_contexts: FxHashMap<DeclKey, FirTowerDataContext>,
    /// `specialTowerDataContexts` of callable references (saved when a reference is postponed).
    pub callable_reference_contexts: FxHashMap<crate::dfa::host::ExprRef, FirTowerDataContext>,
    pub containers: Vec<Container>,
    /// `containingClassDeclarations`.
    pub containing_class_declarations: Vec<ClassSymbol>,
    pub is_inside_assignment_rhs: bool,
    /// `isInsideAnnotationContext`.
    pub is_inside_annotation_context: bool,
    pub anonymous_functions_analyzed_in_dependent_context: FxHashSet<DeclKey>,
    /// Type parameters of the containers (innermost last) for type resolution.
    pub type_parameter_scopes: Vec<std::sync::Arc<[TypeParamId]>>,
    /// `publicApiInlineFunction` (for visibility checks of inline functions).
    pub public_api_inline_function: Option<CallableSymbol>,
}

impl BodyResolveContext {
    pub fn new() -> BodyResolveContext {
        BodyResolveContext {
            file_imports_scope: Vec::new(),
            regular: RegularTowerDataContexts::new(FirTowerDataContext::new()),
            anonymous_function_contexts: FxHashMap::default(),
            callable_reference_contexts: FxHashMap::default(),
            containers: Vec::new(),
            containing_class_declarations: Vec::new(),
            is_inside_assignment_rhs: false,
            is_inside_annotation_context: false,
            anonymous_functions_analyzed_in_dependent_context: FxHashSet::default(),
            type_parameter_scopes: Vec::new(),
            public_api_inline_function: None,
        }
    }

    /// `towerDataContext`.
    pub fn tower_data_context(&self) -> &FirTowerDataContext {
        match self.regular.current() {
            Some(c) => c,
            None => panic!("No regular data context found, towerDataMode = {:?}", self.regular.active_mode),
        }
    }

    /// `replaceTowerDataContext`.
    pub fn replace_tower_data_context(&mut self, new_context: FirTowerDataContext) {
        self.regular = self.regular.replace_currently_active_context(new_context);
    }

    /// `containerIfAny`.
    pub fn container_if_any(&self) -> Option<&Container> {
        self.containers.last()
    }

    /// `addLocalScope`.
    pub fn add_local_scope(&mut self, scope: FirLocalScope) {
        let c = self.tower_data_context().add_local_scope(scope);
        self.replace_tower_data_context(c);
    }

    /// `addReceiver`.
    pub fn add_receiver(&mut self, name: Option<Name>, receiver: ImplicitValueRef) {
        let c = self.tower_data_context().add_receiver(name, receiver);
        self.replace_tower_data_context(c);
    }

    /// `addNonLocalTowerDataElements`.
    pub fn add_non_local_tower_data_elements(&mut self, elements: &[FirTowerDataElement]) {
        let c = self.tower_data_context().add_non_local_tower_data_elements(elements);
        self.replace_tower_data_context(c);
    }

    /// `storeVariable`.
    pub fn store_variable(&mut self, name: Name, symbol: CallableSymbol) {
        let c = self.tower_data_context().add_local_variable(name, symbol);
        self.replace_tower_data_context(c);
    }

    /// `updateLastScope { storeFunction(...) }`.
    pub fn store_function(&mut self, name: Name, symbol: CallableSymbol) {
        let Some(last) = self.tower_data_context().local_scopes().last().cloned() else { return };
        let c = self.tower_data_context().set_last_local_scope(last.store_function(name, symbol));
        self.replace_tower_data_context(c);
    }

    /// `updateLastScope { storeBackingField(...) }`.
    pub fn store_backing_field(&mut self, symbol: CallableSymbol) {
        let Some(last) = self.tower_data_context().local_scopes().last().cloned() else { return };
        let c = self.tower_data_context().set_last_local_scope(last.store_backing_field(symbol));
        self.replace_tower_data_context(c);
    }

    /// `storeClassOrTypealiasIfNotNested`.
    pub fn store_class_or_typealias_if_not_nested(&mut self, name: Name, symbol: ClassSymbol) {
        if matches!(self.container_if_any(), Some(Container::Class { .. })) {
            return;
        }
        let Some(last) = self.tower_data_context().local_scopes().last().cloned() else { return };
        let c = self.tower_data_context().set_last_local_scope(last.store_class_or_type_alias(name, symbol));
        self.replace_tower_data_context(c);
    }

    /// The scopes of the current position for type resolution (`createCurrentScopeList`):
    /// the classifier scopes of the tower, innermost first.
    pub fn current_classifier_scopes(&self) -> Vec<Scope> {
        let mut out = Vec::new();
        for e in self.tower_data_context().tower_data_elements().iter().rev() {
            match &e.scope {
                Some(TowerScope::Classifier(s)) => out.push(s.clone()),
                Some(TowerScope::Local(l)) => {
                    if !l.classifiers().is_empty() {
                        out.push(Scope::LocalClassifiers(l.classifiers().iter().rev().copied().collect()));
                    }
                }
                // `createCurrentScopeList()`: the static scope of the class and the static scope
                // of its companion object (`companionStaticScope`, no owner symbol).
                Some(TowerScope::Member(s)) => {
                    if let Some(owner) = e.static_scope_owner_symbol.or_else(|| s.nested_classifier_owner()) {
                        out.push(match s.nested_classifier_substitution() {
                            Some(substitution) => Scope::NestedClassifierWithSubstitution(owner, substitution.clone()),
                            None => Scope::NestedClassifier(owner),
                        });
                    }
                }
                None => {}
            }
        }
        out
    }
}

impl Default for BodyResolveContext {
    fn default() -> Self {
        Self::new()
    }
}

/// `FirClass.staticScope(holder)` of a Kotlin class: nested classifiers and static callables
/// (`FirKotlinScopeProvider.getStaticScope`).
pub struct ClassStaticScope {
    class: ClassSymbol,
    nested: Option<NamesAwareRef>,
    statics: Option<NamesAwareRef>,
    callable_names: NameSet,
    classifier_names: NameSet,
}

impl FirScope for ClassStaticScope {
    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        if let Some(n) = self.nested {
            n.process_classifiers_by_name_with_substitution(name, processor);
        }
    }
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        if let Some(s) = self.statics {
            s.process_functions_by_name(name, processor);
        }
    }
    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        if let Some(s) = self.statics {
            s.process_properties_by_name(name, processor);
        }
    }
}

impl ContainingNamesAwareScope for ClassStaticScope {
    fn callable_names(&self) -> &NameSet {
        &self.callable_names
    }
    fn classifier_names(&self) -> &NameSet {
        &self.classifier_names
    }
    fn nested_classifier_owner(&self) -> Option<ClassSymbol> {
        self.nested.map(|_| self.class)
    }
}

/// `FirNestedClassifierScopeWithSubstitution(staticScope, substitutor)`: the static scope of a
/// super class as its subclasses see it (`wrapNestedClassifierScopeWithSubstitutionForSuperType`):
/// an inner class found in it carries the arguments of the supertype (`Base` inside
/// `class Sub : Outer<Int>()` is `Outer<Int>.Base`).
pub struct NestedClassifierScopeWithSubstitution {
    original: NamesAwareRef,
    /// `createSubstitutionForSupertype(superType, session)`, in the forms of classifier scopes
    /// (type resolution) and of member scopes (constructors).
    substitution: crate::scopes::ScopeSubstitution,
    substitutor: ScopeSubstitutor,
}

impl FirScope for NestedClassifierScopeWithSubstitution {
    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        self.original.process_classifiers_by_name_with_substitution(name, &mut |symbol, _| match symbol {
            ClassifierSymbol::Class(c) if crate::calls::symbol_utils::is_inner_class(c) => processor(symbol, &self.substitutor),
            _ => processor(symbol, &ScopeSubstitutor::EMPTY),
        });
    }
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.original.process_functions_by_name(name, processor);
    }
    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.original.process_properties_by_name(name, processor);
    }
    fn process_declared_constructors(&self, processor: &mut dyn FnMut(CallableSymbol)) {
        self.original.process_declared_constructors(processor);
    }
    fn may_contain_name(&self, name: Name) -> bool {
        self.original.may_contain_name(name)
    }
}

impl ContainingNamesAwareScope for NestedClassifierScopeWithSubstitution {
    fn callable_names(&self) -> &NameSet {
        self.original.callable_names()
    }
    fn classifier_names(&self) -> &NameSet {
        self.original.classifier_names()
    }
    fn has_definitely_no_static_members(&self) -> bool {
        self.original.has_definitely_no_static_members()
    }
    fn nested_classifier_owner(&self) -> Option<ClassSymbol> {
        self.original.nested_classifier_owner()
    }
    fn nested_classifier_substitution(&self) -> Option<&crate::scopes::ScopeSubstitution> {
        Some(&self.substitution)
    }
}

impl BodyResolver {
    /// `superClass.staticScope(holder)?.wrapNestedClassifierScopeWithSubstitutionForSuperType(
    /// superType, session)`. The wrapper only changes what inner classes are found with, so a
    /// scope without classifiers or a supertype without arguments is used as it is.
    fn static_scope_of_super_type(&self, super_class: ClassSymbol, super_type: TypeId) -> Option<TowerScope> {
        let TowerScope::Member(original) = self.static_scope(super_class)? else { unreachable!("static scopes are member scopes") };
        if original.classifier_names().is_empty() {
            return Some(TowerScope::Member(original));
        }
        let substitution = crate::scopes::substitution_of_supertype(self.r, self.session, super_type);
        if substitution.is_empty() {
            return Some(TowerScope::Member(original));
        }
        let substitutor = substitution.to_scope_substitutor();
        let wrapped = self.phase.super_type_static_scopes.get_or_insert_with((self.session, super_class, substitutor.clone()), || {
            crate::member_scopes::concurrent::leak(NestedClassifierScopeWithSubstitution { original, substitution, substitutor }) as NamesAwareRef
        });
        Some(TowerScope::Member(wrapped))
    }

    /// `FirClass.staticScope(holder)`.
    pub fn static_scope(&self, class: ClassSymbol) -> Option<TowerScope> {
        let ss = self.ss;
        self.phase.static_scopes.get_or_insert_with((self.session, class), || Self::create_static_scope(ss, class)).map(TowerScope::Member)
    }

    fn create_static_scope(ss: &'static crate::member_scopes::ScopeSession, class: ClassSymbol) -> Option<NamesAwareRef> {
        let nested = ss.nested_classifier_scope(class).map(|n| n as NamesAwareRef);
        let statics = ss.static_callable_member_scope(class);
        if nested.is_none() && statics.is_none() {
            return None;
        }
        let callable_names = statics.map(|s| s.callable_names().clone()).unwrap_or_default();
        let classifier_names = nested.map(|s| s.classifier_names().clone()).unwrap_or_default();
        let leaked: NamesAwareRef = crate::member_scopes::concurrent::leak(ClassStaticScope { class, nested, statics, callable_names, classifier_names });
        Some(leaked)
    }

    /// `collectTowerDataElementsForClass(owner, defaultType)`.
    pub fn collect_tower_data_elements_for_class(&mut self, owner: ClassSymbol, default_type: TypeId) -> TowerElementsForClass {
        let companion_object = self.companion_object_symbol(owner);
        let companion_receiver = companion_object.map(|c| ImplicitValue::dispatch_receiver(c, crate::member_scopes::default_type(c), self.class_source(c)));
        let mut super_elements = Vec::new();
        // `lookupSuperTypes(owner, lookupInterfaces = false, deep = true, substituteTypes = true)`.
        let super_types = crate::scopes::lookup_super_classes(self.r, self.session, owner, &|c| self.r.supertypes(c).to_vec());
        for (super_type, _) in super_types {
            let expanded = self.fully_expanded_type(super_type);
            let Some(super_class) = expanded.class_id().and_then(|c| self.r.class_like(self.session, c)) else { continue };
            if !matches!(super_class.data().like, ClassLikeKind::Class(_)) {
                continue;
            }
            if let Some(s) = self.static_scope_of_super_type(super_class, expanded) {
                super_elements.push(FirTowerDataElement::for_static_scope_linking(s, Some(super_class)));
            }
            if let Some(c) = self.companion_object_symbol(super_class) {
                let r = ImplicitValue::dispatch_receiver(c, crate::member_scopes::default_type(c), self.class_source(c));
                super_elements.push(FirTowerDataElement::of_receiver(r));
            }
        }
        super_elements.reverse();
        let this_receiver = ImplicitValue::dispatch_receiver(owner, default_type, self.class_source(owner));
        let is_regular = matches!(owner.data().like, ClassLikeKind::Class(_));
        TowerElementsForClass {
            this_receiver,
            static_scope: self.static_scope(owner),
            static_scope_owner_symbol: is_regular.then_some(owner),
            companion_receiver,
            companion_static_scope: companion_object.and_then(|c| self.static_scope(c)),
            super_classes_statics_and_companion_receivers: super_elements,
        }
    }

    /// `withScopesForClass(owner) { f }`.
    pub fn with_scopes_for_class<R>(
        &mut self,
        owner: ClassSymbol,
        label_name: Option<Name>,
        primary_constructor_parameters: Option<(FirLocalScope, FirLocalScope)>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let ty = crate::member_scopes::default_type(owner);
        let elements = self.collect_tower_data_elements_for_class(owner, ty);
        let current = self.context.tower_data_context().clone();
        let base = current.add_non_local_tower_data_elements(&elements.super_classes_statics_and_companion_receivers);
        let statics = base.add_companion_and_static_scopes(&elements);
        let companion_receiver = elements.companion_receiver.clone();
        let statics_and_companion = match &companion_receiver {
            None => statics.clone(),
            Some(c) => base.add_receiver(None, c.clone()).add_companion_and_static_scopes(&elements),
        };
        let type_parameter_scope = self.class_type_parameter_scope(owner);
        let with_type_parameters = match &type_parameter_scope {
            Some(tp) => current
                .add_non_local_tower_data_elements(&elements.super_classes_statics_and_companion_receivers)
                .add_receiver_if_not_null(None, companion_receiver.clone())
                .add_companion_and_static_scopes(&elements)
                .add_non_local_scope(tp.clone()),
            None => statics_and_companion.clone(),
        };
        let for_members_resolution = with_type_parameters.add_receiver(label_name, elements.this_receiver.clone());
        let scope_for_enum_entries = with_type_parameters.clone();
        let is_singleton = matches!(owner.data().like, ClassLikeKind::Class(ClassKind::Object | ClassKind::EnumEntry));
        let for_nested_classes = if is_singleton {
            for_members_resolution.clone()
        } else {
            let inaccessible = ImplicitValue::inaccessible(owner, ty, InaccessibleReceiverKind::OuterClassOfNonInner, self.class_source(owner));
            statics_and_companion.add_receiver(label_name, inaccessible)
        };
        let inaccessible_this_in_header = ImplicitValue::inaccessible(owner, ty, InaccessibleReceiverKind::ClassHeader, self.class_source(owner));
        let for_constructor_header = current
            .add_receiver(label_name, inaccessible_this_in_header)
            .add_non_local_tower_data_elements(&elements.super_classes_statics_and_companion_receivers)
            .add_receiver_if_not_null(None, companion_receiver)
            .add_companion_and_static_scopes(&elements)
            .add_non_local_scope_if_not_null(type_parameter_scope);
        let (pure, all) = match primary_constructor_parameters {
            Some((p, a)) => (Some(p), Some(a)),
            None => (None, None),
        };
        let new_contexts = RegularTowerDataContexts {
            modes: [
                Some(for_members_resolution),
                Some(for_nested_classes),
                None,
                Some(statics),
                Some(for_constructor_header),
                Some(scope_for_enum_entries),
            ],
            primary_constructor_pure_parameters_scope: pure,
            primary_constructor_all_parameters_scope: all,
            active_mode: TowerDataMode::Regular,
        };
        self.with_tower_data_contexts(new_contexts, f)
    }

    /// `withTowerDataContexts(newContexts) { f }`.
    pub fn with_tower_data_contexts<R>(&mut self, new_contexts: RegularTowerDataContexts, f: impl FnOnce(&mut Self) -> R) -> R {
        let old = std::mem::replace(&mut self.context.regular, new_contexts);
        let r = f(self);
        self.context.regular = old;
        r
    }

    /// `withTowerDataContext(newContext) { f }`.
    pub fn with_tower_data_context<R>(&mut self, new_context: FirTowerDataContext, f: impl FnOnce(&mut Self) -> R) -> R {
        let initial = self.context.tower_data_context().clone();
        self.context.replace_tower_data_context(new_context);
        let r = f(self);
        self.context.replace_tower_data_context(initial);
        r
    }

    /// `withTowerDataCleanup { f }`.
    pub fn with_tower_data_cleanup<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let initial = self.context.tower_data_context().clone();
        let r = f(self);
        self.context.replace_tower_data_context(initial);
        r
    }

    /// `withTowerDataModeCleanup { f }`.
    pub fn with_tower_data_mode_cleanup<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let initial = self.context.regular.active_mode;
        let r = f(self);
        self.context.regular = self.context.regular.replace_tower_data_mode(initial);
        r
    }

    /// `withTowerDataMode(mode) { f }`.
    pub fn with_tower_data_mode<R>(&mut self, mode: TowerDataMode, f: impl FnOnce(&mut Self) -> R) -> R {
        self.with_tower_data_mode_cleanup(|this| {
            this.context.regular = this.context.regular.replace_tower_data_mode(mode);
            f(this)
        })
    }

    /// `withContainer(declaration) { f }`.
    pub fn with_container<R>(&mut self, container: Container, f: impl FnOnce(&mut Self) -> R) -> R {
        self.context.containers.push(container);
        let declaration = match container {
            Container::Class { symbol, .. } => Some(crate::calls::ContainingDeclaration::Class(symbol)),
            Container::Callable { symbol, .. } => Some(crate::calls::ContainingDeclaration::Callable(symbol)),
            _ => None,
        };
        if let Some(d) = declaration {
            self.calls.containing_declarations.push(d);
        }
        // `withPublicApiInlineFunctionIfApplicable` of named functions and property accessors.
        let public_api_inline_function = self.context.public_api_inline_function;
        if let Container::Callable { symbol, kind: CallableContainerKind::Function | CallableContainerKind::PropertyAccessor, .. } = container {
            if self.is_public_inline(symbol) {
                self.context.public_api_inline_function = Some(symbol);
            }
        }
        let r = f(self);
        self.context.public_api_inline_function = public_api_inline_function;
        if declaration.is_some() {
            self.calls.containing_declarations.pop();
        }
        self.context.containers.pop();
        r
    }

    /// `FirFunction.isPublicInline`: inline (an accessor also when its property is) with a
    /// public-API `publishedApiEffectiveVisibility ?: effectiveVisibility` (public or protected
    /// in non-local classes that are public, protected or `@PublishedApi internal`).
    fn is_public_inline(&self, symbol: CallableSymbol) -> bool {
        use ktrs_sema::hir::Visibility;
        use ktrs_sema::symbols::status_flags as sf;
        let property = (symbol.kind() == ktrs_sema::symbols::CallableKind::PropertyAccessor)
            .then(|| self.context.containers.iter().rev().find_map(|c| match c {
                Container::Callable { symbol: p, kind: CallableContainerKind::Property, .. } => Some(*p),
                _ => None,
            }))
            .flatten();
        let inline = |s: CallableSymbol| s.data().status.get().is_some_and(|st| st.has(sf::INLINE));
        if !inline(symbol) && !property.is_some_and(inline) {
            return false;
        }
        let published_api = ktrs_sema::standard::standard_class_ids().annotations.published_api;
        let is_published = |annotations: Option<&Box<[ktrs_sema::symbols::AnnotationValue]>>| annotations.is_some_and(|a| a.iter().any(|x| x.class_id == published_api));
        let public_api = |v: Visibility, published: bool| matches!(v, Visibility::Public | Visibility::Protected) || v == Visibility::Internal && published;
        let Some(status) = symbol.data().status.get() else { return false };
        let owner = property.unwrap_or(symbol);
        if crate::calls::symbol_utils::is_local(owner) || !public_api(status.visibility, is_published(owner.data().annotations.get())) {
            return false;
        }
        let mut next = owner.data().dispatch_class;
        while let Some(id) = next {
            if id.is_local() {
                return false;
            }
            let Some(class) = self.r.class_like(self.session, id) else { return false };
            let Some(st) = class.data().status.get() else { return false };
            if !public_api(st.visibility, is_published(class.data().annotations.get())) {
                return false;
            }
            next = id.outer();
        }
        true
    }

    /// `withContainingClass(declaration) { f }`.
    pub fn with_containing_class<R>(&mut self, class: ClassSymbol, f: impl FnOnce(&mut Self) -> R) -> R {
        self.context.containing_class_declarations.push(class);
        let r = f(self);
        self.context.containing_class_declarations.pop();
        r
    }

    /// `withTypeParametersOf(declaration) { f }`.
    pub fn with_type_parameters_of<R>(&mut self, params: &[TypeParamId], f: impl FnOnce(&mut Self) -> R) -> R {
        if params.is_empty() {
            return f(self);
        }
        let arc: std::sync::Arc<[TypeParamId]> = params.into();
        self.context.type_parameter_scopes.push(arc.clone());
        let r = self.with_tower_data_cleanup(|this| {
            let scope = TowerScope::Classifier(Scope::TypeParameters(arc));
            this.context.add_non_local_tower_data_elements(&[FirTowerDataElement::of_scope(scope, false)]);
            f(this)
        });
        self.context.type_parameter_scopes.pop();
        r
    }

    /// `withSwitchedTowerDataModeForStaticNestedClass(regularClass) { f }`.
    pub fn with_switched_tower_data_mode_for_static_nested_class<R>(&mut self, class: ClassSymbol, f: impl FnOnce(&mut Self) -> R) -> R {
        self.with_tower_data_mode_cleanup(|this| {
            if !this.r.is_inner(class) && matches!(this.context.container_if_any(), Some(Container::Class { is_anonymous_object: false, .. })) {
                let mode = if this.r.is_companion(class) { TowerDataMode::CompanionObject } else { TowerDataMode::NestedClass };
                this.context.regular = this.context.regular.replace_tower_data_mode(mode);
            }
            f(this)
        })
    }

    /// `withLabelAndReceiverType(labelName, owner, type) { f }` (extension receiver and context
    /// parameters of a callable).
    pub fn with_label_and_receiver_type<R>(
        &mut self,
        label_name: Option<Name>,
        owner: CallableSymbol,
        receiver_type: Option<TypeId>,
        context_parameters: &[(CallableSymbol, TypeId, bool)],
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.with_tower_data_cleanup(|this| {
            let values: Vec<ImplicitValueRef> = context_parameters
                .iter()
                .filter(|(_, _, is_legacy)| !*is_legacy)
                .map(|(p, t, _)| ImplicitValue::context_parameter(*p, owner, *t, ktrs_sema::hir::Source::NONE))
                .collect();
            let c = this.context.tower_data_context().add_context_groups(values);
            this.context.replace_tower_data_context(c);
            if let Some(t) = receiver_type {
                let receiver = ImplicitValue::extension_receiver(owner, t, ktrs_sema::hir::Source::NONE);
                this.context.add_receiver(label_name, receiver);
            }
            f(this)
        })
    }

    /// `forPropertyInitializer { f }`: initializers see the pure primary constructor parameters
    /// and the class under initialization.
    pub fn for_property_initializer<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        self.with_tower_data_cleanup(|this| {
            if let Some(scope) = this.context.regular.primary_constructor_pure_parameters_scope.clone() {
                this.context.add_local_scope(scope);
            }
            f(this)
        })
    }

    /// The type parameter scope of a regular class (`FirMemberTypeParameterScope`), own
    /// type parameters only.
    fn class_type_parameter_scope(&self, owner: ClassSymbol) -> Option<TowerScope> {
        if !matches!(owner.data().like, ClassLikeKind::Class(_)) {
            return None;
        }
        let own: Vec<TypeParamId> = owner.data().type_parameters.iter().copied().filter(|p| crate::session::is_own_type_parameter(*p, owner)).collect();
        crate::scopes::type_parameter_scope(&own).map(TowerScope::Classifier)
    }

    /// `FirRegularClass.companionObjectSymbol`.
    pub fn companion_object_symbol(&self, class: ClassSymbol) -> Option<ClassSymbol> {
        let name = class.data().companion_name()?;
        crate::scopes::nested_classifier(self.r, self.session, class, name)
    }

    fn class_source(&self, _class: ClassSymbol) -> ktrs_sema::hir::Source {
        ktrs_sema::hir::Source::NONE
    }

    /// `ConeKotlinType.fullyExpandedType(session)`.
    pub fn fully_expanded_type(&self, t: TypeId) -> TypeId {
        let env = self.r.env(self.session);
        use ktrs_sema::typesystem::TypeEnv;
        env.expand_type_alias(t).unwrap_or(t)
    }

    /// Scope over declared parameters of a constructor (`buildConstructorParametersScope`).
    pub fn constructor_parameters_scope(&self, params: &[(Name, CallableSymbol)]) -> FirLocalScope {
        params.iter().fold(FirLocalScope::new(), |s, (n, p)| s.store_variable(*n, *p))
    }

    /// Unused helper retained for symmetry with `DeclId`-keyed containers.
    pub fn decl_key(&self, decl: DeclId) -> DeclKey {
        DeclKey { body: self.body_id, decl }
    }
}
