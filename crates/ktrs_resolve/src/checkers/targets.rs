//! Annotation and modifier targets of declarations.
//!
//! Port of core/compiler.common/src/org/jetbrains/kotlin/descriptors/annotations/KotlinTarget.kt,
//! core/compiler.common/src/org/jetbrains/kotlin/resolve/AnnotationTargetLists.kt,
//! `getActualTargetList` of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/
//! analysis/checkers/FirHelpers.kt and `FirProperty.hasBackingField` /
//! `hasAnnotatableBackingField` of compiler/fir/tree/src/org/jetbrains/kotlin/fir/declarations/
//! utils/declarationAttributes.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to
//! Rust over HIR declarations.

use ktrs_sema::hir::{ClassKind, Decl, DeclKind, Desugaring, Modifiers, SrcKind};
use ktrs_syntax::kind::SyntaxKind;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::context::Arena;

/// `KotlinTarget`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum KotlinTarget {
    Class,
    AnnotationClass,
    TypeParameter,
    Property,
    Field,
    LocalVariable,
    ValueParameter,
    Constructor,
    Function,
    PropertyGetter,
    PropertySetter,
    Type,
    Expression,
    File,
    Typealias,
    TypeProjection,
    StarProjection,
    PropertyParameter,
    ClassOnly,
    Object,
    StandaloneObject,
    CompanionObject,
    Interface,
    EnumClass,
    EnumEntry,
    LocalClass,
    LocalFunction,
    MemberFunction,
    CompanionMemberFunction,
    TopLevelFunction,
    CompanionExtensionFunction,
    MemberProperty,
    CompanionMemberProperty,
    MemberPropertyWithBackingField,
    MemberPropertyWithDelegate,
    MemberPropertyWithoutFieldOrDelegate,
    TopLevelProperty,
    CompanionExtensionProperty,
    TopLevelPropertyWithBackingField,
    TopLevelPropertyWithDelegate,
    TopLevelPropertyWithoutFieldOrDelegate,
    BackingField,
    Initializer,
    DestructuringDeclaration,
    LambdaExpression,
    AnonymousFunction,
    ObjectLiteral,
}

impl KotlinTarget {
    /// `KotlinTarget.description`.
    pub fn description(self) -> &'static str {
        use KotlinTarget::*;
        match self {
            Class => "class",
            AnnotationClass => "annotation class",
            TypeParameter => "type parameter",
            Property => "property",
            Field => "field",
            LocalVariable => "local variable",
            ValueParameter => "value parameter",
            Constructor => "constructor",
            Function => "function",
            PropertyGetter => "getter",
            PropertySetter => "setter",
            Type => "type usage",
            Expression => "expression",
            File => "file",
            Typealias => "typealias",
            TypeProjection => "type projection",
            StarProjection => "star projection",
            PropertyParameter => "property constructor parameter",
            ClassOnly => "class",
            Object => "object",
            StandaloneObject => "standalone object",
            CompanionObject => "companion object",
            Interface => "interface",
            EnumClass => "enum class",
            EnumEntry => "enum entry",
            LocalClass => "local class",
            LocalFunction => "local function",
            MemberFunction => "member function",
            CompanionMemberFunction => "companion member function",
            TopLevelFunction => "top level function",
            CompanionExtensionFunction => "companion extension function",
            MemberProperty => "member property",
            CompanionMemberProperty => "companion member property",
            MemberPropertyWithBackingField => "member property with backing field",
            MemberPropertyWithDelegate => "member property with delegate",
            MemberPropertyWithoutFieldOrDelegate => "member property without backing field or delegate",
            TopLevelProperty => "top level property",
            CompanionExtensionProperty => "companion extension property",
            TopLevelPropertyWithBackingField => "top level property with backing field",
            TopLevelPropertyWithDelegate => "top level property with delegate",
            TopLevelPropertyWithoutFieldOrDelegate => "top level property without backing field or delegate",
            BackingField => "backing field",
            Initializer => "initializer",
            DestructuringDeclaration => "destructuring declaration",
            LambdaExpression => "lambda expression",
            AnonymousFunction => "anonymous function",
            ObjectLiteral => "object literal",
        }
    }
}

impl KotlinTarget {
    /// `KotlinTarget.entries` in declaration order.
    pub const ALL: [KotlinTarget; 47] = {
        use KotlinTarget::*;
        [
            Class, AnnotationClass, TypeParameter, Property, Field, LocalVariable, ValueParameter, Constructor, Function, PropertyGetter, PropertySetter, Type,
            Expression, File, Typealias, TypeProjection, StarProjection, PropertyParameter, ClassOnly, Object, StandaloneObject, CompanionObject, Interface,
            EnumClass, EnumEntry, LocalClass, LocalFunction, MemberFunction, CompanionMemberFunction, TopLevelFunction, CompanionExtensionFunction,
            MemberProperty, CompanionMemberProperty, MemberPropertyWithBackingField, MemberPropertyWithDelegate, MemberPropertyWithoutFieldOrDelegate,
            TopLevelProperty, CompanionExtensionProperty, TopLevelPropertyWithBackingField, TopLevelPropertyWithDelegate,
            TopLevelPropertyWithoutFieldOrDelegate, BackingField, Initializer, DestructuringDeclaration, LambdaExpression, AnonymousFunction, ObjectLiteral,
        ]
    };

    /// `KotlinTarget.isDefault`.
    pub fn is_default(self) -> bool {
        use KotlinTarget::*;
        matches!(
            self,
            Class | AnnotationClass | Property | Field | LocalVariable | ValueParameter | Constructor | Function | PropertyGetter | PropertySetter | BackingField
        )
    }

    /// `KotlinTarget.name` (`MEMBER_PROPERTY`, ...).
    pub fn name(self) -> String {
        let mut out = String::new();
        for (i, ch) in format!("{self:?}").chars().enumerate() {
            if ch.is_ascii_uppercase() && i > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_uppercase());
        }
        out
    }

    /// `KotlinTarget.entries.firstOrNull { it.name == name }`.
    pub fn from_name(name: &str) -> Option<KotlinTarget> {
        Self::ALL.into_iter().find(|t| t.name() == name)
    }

    /// `KotlinTarget.USE_SITE_MAPPING`.
    pub fn use_site_mapping(t: ktrs_sema::hir::AnnotationUseSiteTarget) -> Option<KotlinTarget> {
        use ktrs_sema::hir::AnnotationUseSiteTarget as U;
        Some(match t {
            U::ConstructorParameter | U::Receiver | U::SetterParameter => KotlinTarget::ValueParameter,
            U::Field | U::PropertyDelegateField => KotlinTarget::Field,
            U::Property => KotlinTarget::Property,
            U::File => KotlinTarget::File,
            U::PropertyGetter => KotlinTarget::PropertyGetter,
            U::PropertySetter => KotlinTarget::PropertySetter,
            U::All => return None,
        })
    }
}

use KotlinTarget as T;

pub const ANNOTATION_CLASS_LIST: &[KotlinTarget] = &[T::AnnotationClass, T::Class];
pub const LOCAL_CLASS_LIST: &[KotlinTarget] = &[T::LocalClass, T::Class];
pub const CLASS_LIST: &[KotlinTarget] = &[T::ClassOnly, T::Class];
pub const COMPANION_OBJECT_LIST: &[KotlinTarget] = &[T::CompanionObject, T::Object, T::Class];
pub const OBJECT_LIST: &[KotlinTarget] = &[T::StandaloneObject, T::Object, T::Class];
pub const INTERFACE_LIST: &[KotlinTarget] = &[T::Interface, T::Class];
pub const ENUM_LIST: &[KotlinTarget] = &[T::EnumClass, T::Class];
pub const ENUM_ENTRY_LIST: &[KotlinTarget] = &[T::EnumEntry, T::Property, T::Field];
pub const PROPERTY_SETTER_LIST: &[KotlinTarget] = &[T::PropertySetter];
pub const PROPERTY_GETTER_LIST: &[KotlinTarget] = &[T::PropertyGetter];
pub const FUNCTION_LIST: &[KotlinTarget] = &[T::Function];
pub const FILE_LIST: &[KotlinTarget] = &[T::File];

/// `KotlinTarget.classActualTargets`.
pub fn class_actual_targets(kind: ClassKind, is_inner: bool, is_companion: bool, is_local: bool) -> &'static [KotlinTarget] {
    match kind {
        ClassKind::AnnotationClass => ANNOTATION_CLASS_LIST,
        ClassKind::Class => {
            if !is_inner && is_local {
                LOCAL_CLASS_LIST
            } else {
                CLASS_LIST
            }
        }
        ClassKind::Object => {
            if is_companion {
                COMPANION_OBJECT_LIST
            } else {
                OBJECT_LIST
            }
        }
        ClassKind::Interface => INTERFACE_LIST,
        ClassKind::EnumClass => {
            if is_local {
                LOCAL_CLASS_LIST
            } else {
                ENUM_LIST
            }
        }
        ClassKind::EnumEntry => ENUM_ENTRY_LIST,
    }
}

/// `AnnotationTargetList`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnnotationTargetList {
    pub default_targets: Vec<KotlinTarget>,
    pub can_be_substituted: Vec<KotlinTarget>,
    pub only_with_use_site_target: Vec<KotlinTarget>,
}

impl AnnotationTargetList {
    fn of(default_targets: &[KotlinTarget]) -> AnnotationTargetList {
        AnnotationTargetList { default_targets: default_targets.to_vec(), can_be_substituted: Vec::new(), only_with_use_site_target: Vec::new() }
    }
    fn extra(mut self, t: &[KotlinTarget]) -> Self {
        self.can_be_substituted = t.to_vec();
        self
    }
    fn only_with_use_site(mut self, t: &[KotlinTarget]) -> Self {
        self.only_with_use_site_target = t.to_vec();
        self
    }
}

/// `AnnotationTargetLists` (`T_*`).
pub mod lists {
    use super::{AnnotationTargetList as L, KotlinTarget as T};

    pub fn typealias() -> L {
        L::of(&[T::Typealias])
    }
    pub fn local_variable() -> L {
        L::of(&[T::LocalVariable]).only_with_use_site(&[T::PropertySetter, T::ValueParameter])
    }
    pub fn catch_parameter() -> L {
        L::of(&[T::LocalVariable, T::ValueParameter])
    }
    pub fn destructuring_declaration() -> L {
        L::of(&[T::DestructuringDeclaration])
    }
    pub fn destructuring_declaration_new() -> L {
        L::of(&[T::DestructuringDeclaration]).extra(&[T::LocalVariable])
    }
    fn property_targets(l: L, backing_field: bool, delegate: bool) -> L {
        let l = if backing_field { l.extra(&[T::Field]) } else { l };
        if delegate {
            l.only_with_use_site(&[T::ValueParameter, T::PropertyGetter, T::PropertySetter, T::Field])
        } else {
            l.only_with_use_site(&[T::ValueParameter, T::PropertyGetter, T::PropertySetter])
        }
    }
    pub fn member_property(backing_field: bool, delegate: bool, is_companion_member: bool) -> L {
        let first = if backing_field {
            T::MemberPropertyWithBackingField
        } else if delegate {
            T::MemberPropertyWithDelegate
        } else {
            T::MemberPropertyWithoutFieldOrDelegate
        };
        let second = if is_companion_member { T::CompanionMemberProperty } else { T::MemberProperty };
        property_targets(L::of(&[first, second, T::Property]), backing_field, delegate)
    }
    pub fn top_level_property(backing_field: bool, delegate: bool, is_companion_extension: bool) -> L {
        let first = if backing_field {
            T::TopLevelPropertyWithBackingField
        } else if delegate {
            T::TopLevelPropertyWithDelegate
        } else {
            T::TopLevelPropertyWithoutFieldOrDelegate
        };
        let second = if is_companion_extension { T::CompanionExtensionProperty } else { T::TopLevelProperty };
        property_targets(L::of(&[first, second, T::Property]), backing_field, delegate)
    }
    pub fn property_getter() -> L {
        L::of(&[T::PropertyGetter])
    }
    pub fn property_setter() -> L {
        L::of(&[T::PropertySetter])
    }
    pub fn backing_field() -> L {
        L::of(&[T::BackingField]).extra(&[T::Field])
    }
    pub fn value_parameter_without_val() -> L {
        L::of(&[T::ValueParameter])
    }
    pub fn value_parameter_with_val() -> L {
        L::of(&[T::ValueParameter, T::Property, T::MemberProperty, T::PropertyParameter])
            .extra(&[T::Field])
            .only_with_use_site(&[T::PropertyGetter, T::PropertySetter])
    }
    pub fn file() -> L {
        L::of(&[T::File])
    }
    pub fn constructor() -> L {
        L::of(&[T::Constructor])
    }
    pub fn local_function() -> L {
        L::of(&[T::LocalFunction, T::Function]).only_with_use_site(&[T::ValueParameter])
    }
    pub fn member_function() -> L {
        L::of(&[T::MemberFunction, T::Function]).only_with_use_site(&[T::ValueParameter])
    }
    pub fn companion_member_function() -> L {
        L::of(&[T::CompanionMemberFunction, T::Function]).only_with_use_site(&[T::ValueParameter])
    }
    pub fn companion_extension_function() -> L {
        L::of(&[T::CompanionExtensionFunction, T::Function]).only_with_use_site(&[T::ValueParameter])
    }
    pub fn top_level_function() -> L {
        L::of(&[T::TopLevelFunction, T::Function]).only_with_use_site(&[T::ValueParameter])
    }
    pub fn expression() -> L {
        L::of(&[T::Expression])
    }
    pub fn function_expression() -> L {
        L::of(&[T::AnonymousFunction, T::Function, T::Expression])
    }
    pub fn object_literal() -> L {
        L::of(&[T::ObjectLiteral, T::Class, T::Expression])
    }
    pub fn type_reference() -> L {
        L::of(&[T::Type]).only_with_use_site(&[T::ValueParameter])
    }
    pub fn type_parameter() -> L {
        L::of(&[T::TypeParameter])
    }
    pub fn star_projection() -> L {
        L::of(&[T::StarProjection])
    }
    pub fn type_projection() -> L {
        L::of(&[T::TypeProjection])
    }
    pub fn initializer() -> L {
        L::of(&[T::Initializer])
    }
    pub fn empty() -> L {
        L::of(&[])
    }
}

/// Facts about a declaration's position that `getActualTargetList` reads from FIR.
pub struct DeclPosition {
    /// `isMember`: declared in a class body (or anonymous object).
    pub is_member: bool,
    /// The containing class is an annotation class.
    pub in_annotation_class: bool,
    /// The resolved modality of the declaration is ABSTRACT (`isAbstract`: a member of an
    /// interface without a body is abstract without the modifier).
    pub is_abstract: bool,
}

impl DeclPosition {
    /// The position of a declaration in `owner` (the last containing declaration), with the
    /// resolved status of `symbol`.
    pub fn of(r: &crate::session::Resolver, owner: Option<&Decl>, symbol: Option<crate::checkers::context::Sym>) -> DeclPosition {
        let class_kind = owner.and_then(|c| match &c.kind {
            DeclKind::Class(k) | DeclKind::AnonymousObject(k) => Some(k.class_kind),
            _ => None,
        });
        let is_abstract = match symbol {
            Some(crate::checkers::context::Sym::Callable(c)) => crate::checkers::symbol_renderer::callable_status(r, c).modality == ktrs_sema::hir::Modality::Abstract,
            _ => false,
        };
        DeclPosition { is_member: class_kind.is_some(), in_annotation_class: class_kind == Some(ktrs_sema::hir::ClassKind::AnnotationClass), is_abstract }
    }
}

/// `getActualTargetList(container)` for a declaration.
pub fn actual_target_list(
    tree: &SyntaxTree,
    language: &crate::session::LanguageVersionSettings,
    arena: Arena<'_>,
    d: &Decl,
    pos: &DeclPosition,
) -> AnnotationTargetList {
    match &d.kind {
        DeclKind::Class(c) => AnnotationTargetList::of(class_actual_targets(
            c.class_kind,
            d.modifiers.has(Modifiers::INNER),
            d.modifiers.has(Modifiers::COMPANION),
            c.is_local,
        )),
        DeclKind::EnumEntry { .. } => AnnotationTargetList::of(ENUM_ENTRY_LIST),
        DeclKind::Property(p) => {
            // `symbol is FirLocalPropertySymbol`: a variable declared in a block (members of
            // local classes are not local).
            if d.modifiers.has(Modifiers::LOCAL) || p.is_catch_parameter || p.is_for_loop_parameter || p.is_destructuring_container && p.is_local {
                if p.is_destructuring_container {
                    if super::features::supports(language, super::features::LocalVariableTargetedAnnotationOnDestructuring) {
                        lists::destructuring_declaration_new()
                    } else {
                        lists::destructuring_declaration()
                    }
                } else if p.is_catch_parameter {
                    lists::catch_parameter()
                } else if p.is_for_loop_parameter {
                    lists::value_parameter_without_val()
                } else {
                    lists::local_variable()
                }
            } else if pos.is_member {
                if d.source.kind == SrcKind::Desugared(Desugaring::PropertyFromParameter) {
                    lists::value_parameter_with_val()
                } else {
                    lists::member_property(has_annotatable_backing_field(tree, arena, d, pos.is_abstract), p.delegate.is_some(), false)
                }
            } else {
                let is_companion_extension = p.receiver.is_some() && d.modifiers.has(Modifiers::COMPANION);
                lists::top_level_property(has_annotatable_backing_field(tree, arena, d, pos.is_abstract), p.delegate.is_some(), is_companion_extension)
            }
        }
        DeclKind::ValueParameter(v) => {
            if v.val_or_var.is_some() {
                lists::value_parameter_with_val()
            } else {
                lists::value_parameter_without_val()
            }
        }
        DeclKind::Constructor(_) => lists::constructor(),
        DeclKind::AnonymousFunction(_) => lists::function_expression(),
        DeclKind::Function(f) => {
            // `status.visibility == Visibilities.Local`.
            if d.modifiers.has(Modifiers::LOCAL) {
                lists::local_function()
            } else if pos.is_member {
                lists::member_function()
            } else if f.receiver.is_some() && d.modifiers.has(Modifiers::COMPANION) {
                lists::companion_extension_function()
            } else {
                lists::top_level_function()
            }
        }
        DeclKind::TypeAlias { .. } => lists::typealias(),
        DeclKind::PropertyAccessor(a) => {
            if a.is_getter {
                lists::property_getter()
            } else {
                lists::property_setter()
            }
        }
        DeclKind::BackingField { .. } => {
            if pos.in_annotation_class {
                lists::member_property(false, false, false)
            } else {
                lists::backing_field()
            }
        }
        DeclKind::TypeParameter(_) => lists::type_parameter(),
        DeclKind::AnonymousInitializer { .. } => lists::initializer(),
        DeclKind::AnonymousObject(_) => {
            if d.source.kind == SrcKind::Desugared(Desugaring::EnumInitializer) {
                AnnotationTargetList::of(ENUM_ENTRY_LIST)
            } else {
                lists::object_literal()
            }
        }
        DeclKind::Field { .. } | DeclKind::DanglingModifierList { .. } => lists::empty(),
    }
}

/// `FirProperty.hasAnnotatableBackingField`: `hasBackingField && !(isVal && isLateInit)`.
pub fn has_annotatable_backing_field(tree: &SyntaxTree, arena: Arena<'_>, d: &Decl, is_abstract: bool) -> bool {
    let DeclKind::Property(p) = &d.kind else { return false };
    has_backing_field(tree, arena, d, is_abstract) && !(!p.is_var && d.modifiers.has(Modifiers::LATEINIT))
}

/// `FirProperty.hasBackingField` for a source property. `isReferredViaField` (computed by
/// body resolution upstream) is recovered from the accessor bodies: a `field` reference.
/// `is_abstract`: the resolved modality is ABSTRACT.
pub fn has_backing_field(tree: &SyntaxTree, arena: Arena<'_>, d: &Decl, is_abstract: bool) -> bool {
    let DeclKind::Property(p) = &d.kind else { return false };
    if is_abstract || d.modifiers.has(Modifiers::ABSTRACT) || d.modifiers.has(Modifiers::EXPECT) {
        return false;
    }
    if p.delegate.is_some() {
        return false;
    }
    if let Some(bf) = p.backing_field {
        if let DeclKind::BackingField { is_default: false, .. } = arena.decl(bf).kind {
            return true;
        }
    }
    let accessor = |id: Option<ktrs_sema::hir::DeclId>| {
        id.map(|a| match &arena.decl(a).kind {
            DeclKind::PropertyAccessor(acc) => (acc.body.is_some(), arena.decl(a).modifiers.has(Modifiers::ABSTRACT), arena.decl(a).source),
            _ => (false, false, arena.decl(a).source),
        })
    };
    let Some((getter_has_body, getter_abstract, getter_source)) = accessor(p.getter) else { return true };
    let setter = accessor(p.setter);
    if p.is_var && setter.is_none() {
        return true;
    }
    if let Some((has_body, is_abstract, _)) = setter {
        if !has_body && !is_abstract {
            return true;
        }
    }
    if !getter_has_body && !getter_abstract {
        return true;
    }
    refers_to_field(tree, getter_source.node) || setter.is_some_and(|(_, _, s)| refers_to_field(tree, s.node))
}

/// Whether an accessor body mentions `field` (`isReferredViaField`).
fn refers_to_field(tree: &SyntaxTree, accessor: ktrs_sema::hir::Src) -> bool {
    if accessor.is_none() {
        return false;
    }
    let n = NodeId(accessor.0);
    if tree.kind(n) != SyntaxKind::PROPERTY_ACCESSOR {
        return false;
    }
    tree.descendants(n).any(|c| tree.kind(c) == SyntaxKind::REFERENCE_EXPRESSION && tree.node_text(c) == "field")
}
