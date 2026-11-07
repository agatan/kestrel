//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/scopes/impl/
//! {FirClassDeclaredMemberScope, FirNestedClassifierScope, FirStaticScope, FirOnlyCallablesScope,
//! FirDeclaredMemberScopeProvider}.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust.
//!
//! The declared members of a class are `ClassData::members` (filled when the class symbol is
//! created). Members that compiler plugins generate into a source class
//! (`ClassData::generated`, the `FirGeneratedClassDeclaredMemberScope` /
//! `FirGeneratedClassNestedClassifierScope` that `FirDeclaredMemberScopeProvider` composes after
//! the regular scopes) are processed after the declared ones.

use smallvec::SmallVec;

use ktrs_sema::name::{known, Name};
use ktrs_sema::symbols::{CallableSymbol, ClassMembers, ClassSymbol};
use ktrs_sema::types::{TypeId, TypeParamId};

use super::concurrent::leak;
use super::session::ScopeSession;
use super::subst::ScopeSubstitutor;
use super::{is_function, is_static_raw, is_variable, ClassifierSymbol, ContainingNamesAwareScope, FirScope, NameSet, NamesAwareRef, ScopeEnv};

fn members(class: ClassSymbol) -> &'static ClassMembers {
    match class.data().members.get() {
        Some(m) => m,
        None => panic!("members of {:?} are not indexed", class.class_id()),
    }
}

/// `FirClassDeclaredMemberScopeImpl`: contains both static and non-static members and nested
/// classifiers (KT-62023).
pub struct ClassDeclaredMemberScope {
    pub class: ClassSymbol,
    members: &'static ClassMembers,
    /// Plugin-generated members (`FirNameAwareCompositeScope(listOf(baseScope, generatedScope))`).
    generated: Option<&'static ClassMembers>,
    nested: Option<&'static NestedClassifierScope>,
    callable_names: NameSet,
    has_static_members: bool,
}

impl ClassDeclaredMemberScope {
    fn new(env: &dyn ScopeEnv, nested: Option<&'static NestedClassifierScope>, class: ClassSymbol) -> ClassDeclaredMemberScope {
        let members = members(class);
        let generated = class.data().generated.get().map(|g| &g.members);
        let mut callable_names = NameSet::default();
        for m in std::iter::once(members).chain(generated) {
            callable_names.extend(m.callables.keys().copied());
            if !m.constructors.is_empty() {
                callable_names.insert(known::INIT);
            }
        }
        let has_static_members = std::iter::once(members)
            .chain(generated)
            .flat_map(|m| m.callables.values().flatten().chain(m.constructors.iter()))
            .any(|s| is_static_raw(env, *s));
        ClassDeclaredMemberScope { class, members, generated, nested, callable_names, has_static_members }
    }

    fn callables(&self, name: Name) -> impl Iterator<Item = CallableSymbol> {
        let of = move |m: &'static ClassMembers| m.callables.get(&name).map(|v| &v[..]).unwrap_or(&[]);
        of(self.members).iter().chain(self.generated.map(of).unwrap_or(&[])).copied()
    }
}

impl FirScope for ClassDeclaredMemberScope {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        if name == known::INIT {
            return;
        }
        for s in self.callables(name) {
            if is_function(s) {
                processor(s);
            }
        }
    }

    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        for s in self.callables(name) {
            if is_variable(s) {
                processor(s);
            }
        }
    }

    fn process_declared_constructors(&self, processor: &mut dyn FnMut(CallableSymbol)) {
        for &s in self.members.constructors.iter().chain(self.generated.iter().flat_map(|g| g.constructors.iter())) {
            processor(s);
        }
    }

    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        if let Some(n) = self.nested {
            n.process_classifiers_by_name_with_substitution(name, processor);
        }
    }
}

impl ContainingNamesAwareScope for ClassDeclaredMemberScope {
    fn callable_names(&self) -> &NameSet {
        &self.callable_names
    }
    fn classifier_names(&self) -> &NameSet {
        match self.nested {
            Some(n) => n.classifier_names(),
            None => empty_names(),
        }
    }
    fn has_definitely_no_static_members(&self) -> bool {
        !self.has_static_members
    }
}

pub(crate) fn empty_names() -> &'static NameSet {
    static EMPTY: std::sync::LazyLock<NameSet> = std::sync::LazyLock::new(NameSet::default);
    &EMPTY
}

/// `FirNestedClassifierScopeImpl`: nested classes and type aliases, with the substitution of
/// the outer class's type parameters by themselves.
pub struct NestedClassifierScope {
    pub class: ClassSymbol,
    classifiers: SmallVec<[(Name, ClassSymbol); 4]>,
    names: NameSet,
    substitutor: ScopeSubstitutor,
}

impl NestedClassifierScope {
    fn new(env: &dyn ScopeEnv, class: ClassSymbol) -> Option<NestedClassifierScope> {
        let m = members(class);
        let mut classifiers: SmallVec<[(Name, ClassSymbol); 4]> = SmallVec::new();
        for (name, id) in &m.classifiers {
            match env.class_symbol(*id) {
                Some(c) => classifiers.push((*name, c)),
                None => panic!("nested classifier {id:?} of {:?} has no symbol", class.class_id()),
            }
        }
        // `FirGeneratedClassNestedClassifierScope` after the declared classifiers.
        if let Some(g) = class.data().generated.get() {
            for c in &g.classes {
                let name = c.class_id().short_name();
                if !m.classifiers.contains_key(&name) {
                    classifiers.push((name, *c));
                }
            }
        }
        if classifiers.is_empty() {
            return None;
        }
        classifiers.sort_by_key(|(n, _)| n.as_str());
        let names = classifiers.iter().map(|(n, _)| *n).collect();
        let tps = &class.data().type_parameters;
        let substitutor = if tps.is_empty() {
            ScopeSubstitutor::EMPTY
        } else {
            let map: SmallVec<[(TypeParamId, TypeId); 4]> = tps.iter().map(|p| (*p, TypeId::type_parameter(*p, false))).collect();
            ScopeSubstitutor::by_map(map, true)
        };
        Some(NestedClassifierScope { class, classifiers, names, substitutor })
    }
}

impl FirScope for NestedClassifierScope {
    fn process_classifiers_by_name_with_substitution(&self, name: Name, processor: &mut dyn FnMut(ClassifierSymbol, &ScopeSubstitutor)) {
        if let Some((_, c)) = self.classifiers.iter().find(|(n, _)| *n == name) {
            processor(ClassifierSymbol::Class(*c), &self.substitutor);
        }
    }
}

impl ContainingNamesAwareScope for NestedClassifierScope {
    fn callable_names(&self) -> &NameSet {
        empty_names()
    }
    fn classifier_names(&self) -> &NameSet {
        &self.names
    }
}

/// `FirNameAwareOnlyCallablesScope(FirStaticScope(declaredMemberScope))`: static callables of a
/// class (enum entries, `values`/`valueOf`/`entries`, Java statics), no classifiers.
pub struct StaticScope {
    env: &'static dyn ScopeEnv,
    declared: &'static ClassDeclaredMemberScope,
}

impl FirScope for StaticScope {
    fn process_functions_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.declared.process_functions_by_name(name, &mut |s| {
            if is_static_raw(self.env, s) {
                processor(s)
            }
        });
    }
    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        self.declared.process_properties_by_name(name, &mut |s| {
            if is_static_raw(self.env, s) {
                processor(s)
            }
        });
    }
}

impl ContainingNamesAwareScope for StaticScope {
    fn callable_names(&self) -> &NameSet {
        self.declared.callable_names()
    }
    fn classifier_names(&self) -> &NameSet {
        empty_names()
    }
}

impl ScopeSession {
    /// `session.nestedClassifierScope(klass)` (`None` when the class has no nested classifiers).
    pub fn nested_classifier_scope(&'static self, class: ClassSymbol) -> Option<&'static NestedClassifierScope> {
        self.nested.get_or_insert_with(class, || {
            // Declarations of Java classes are built on demand (`FirLazyJavaDeclarationList`).
            crate::java::facade::ensure_members(class);
            NestedClassifierScope::new(self.env, class).map(leak)
        })
    }

    /// `session.declaredMemberScope(klass)`.
    pub fn declared_member_scope(&'static self, class: ClassSymbol) -> &'static ClassDeclaredMemberScope {
        self.declared.get_or_insert_with(class, || {
            let nested = self.nested_classifier_scope(class);
            leak(ClassDeclaredMemberScope::new(self.env, nested, class))
        })
    }

    /// `FirKotlinScopeProvider.getStaticCallableMemberScope` (not for the backend).
    pub fn static_callable_member_scope(&'static self, class: ClassSymbol) -> Option<NamesAwareRef> {
        // `FirJavaClass.scopeProvider` is `JavaScopeProvider`.
        if class.data().origin.is_java() {
            return crate::java::scopes::java_static_callable_member_scope(self, class);
        }
        self.statics.get_or_insert_with(class, || {
            let declared = self.declared_member_scope(class);
            if declared.has_definitely_no_static_members() {
                return None;
            }
            Some(leak(StaticScope { env: self.env, declared }) as NamesAwareRef)
        })
    }
}
