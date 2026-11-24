//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirModifierChecker.kt, checkers/ModifiersCompatibilityUtils.kt and
//! compiler/psi/psi-frontend-utils/src/org/jetbrains/kotlin/resolve/ModifierCheckerHelpers.kt from
//! the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::{ClassKind, DeclKind, Modifiers, Source, Src, ValueParameterKind};
use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, Containing, DeclNode, Reporter};
use crate::checkers::features::{self, supports};
use crate::checkers::targets::{self, actual_target_list, DeclPosition, KotlinTarget, KotlinTarget as T};
use crate::session::LanguageVersionSettings;

/// `Compatibility`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Compatibility {
    Compatible,
    Redundant,
    ReverseRedundant,
    Repeated,
    Incompatible,
    CompatibleForClassesOnly,
}

fn in_group(group: &[SyntaxKind], a: SyntaxKind, b: SyntaxKind) -> bool {
    a != b && group.contains(&a) && group.contains(&b)
}

/// `compatibility(first, second)` (`mutualCompatibility`; registrations later in
/// `buildCompatibilityMap` override earlier ones).
fn compatibility(first: SyntaxKind, second: SyntaxKind) -> Compatibility {
    use Compatibility::*;
    if first == second {
        return Repeated;
    }
    let pair = (first, second);
    // Reverse registration order: the last matching registration wins.
    if in_group(&[EXPECT_KEYWORD, ACTUAL_KEYWORD], first, second) {
        return Incompatible;
    }
    if in_group(&[SEALED_KEYWORD, INNER_KEYWORD], first, second) {
        return Incompatible;
    }
    if in_group(&[CROSSINLINE_KEYWORD, NOINLINE_KEYWORD], first, second) {
        return Incompatible;
    }
    if in_group(&[PRIVATE_KEYWORD, ABSTRACT_KEYWORD], first, second) || in_group(&[PRIVATE_KEYWORD, OPEN_KEYWORD], first, second) {
        return CompatibleForClassesOnly;
    }
    if in_group(&[PRIVATE_KEYWORD, OVERRIDE_KEYWORD], first, second) {
        return Incompatible;
    }
    if in_group(&[CONST_KEYWORD, OVERRIDE_KEYWORD], first, second)
        || in_group(&[CONST_KEYWORD, OPEN_KEYWORD], first, second)
        || in_group(&[CONST_KEYWORD, ABSTRACT_KEYWORD], first, second)
    {
        return Incompatible;
    }
    match pair {
        (SEALED_KEYWORD, ABSTRACT_KEYWORD) => return Redundant,
        (ABSTRACT_KEYWORD, SEALED_KEYWORD) => return ReverseRedundant,
        (ABSTRACT_KEYWORD, OPEN_KEYWORD) => return Redundant,
        (OPEN_KEYWORD, ABSTRACT_KEYWORD) => return ReverseRedundant,
        _ => {}
    }
    if in_group(&[DATA_KEYWORD, OBJECT_KEYWORD, EXPECT_KEYWORD], first, second) {
        return Incompatible;
    }
    if in_group(&[INLINE_KEYWORD, VALUE_KEYWORD], first, second) {
        return Incompatible;
    }
    for other in [VALUE_KEYWORD, INLINE_KEYWORD, SEALED_KEYWORD, ABSTRACT_KEYWORD, INNER_KEYWORD, OPEN_KEYWORD] {
        if in_group(&[DATA_KEYWORD, other], first, second) {
            return Incompatible;
        }
    }
    if in_group(&[ABSTRACT_KEYWORD, OPEN_KEYWORD, FINAL_KEYWORD, SEALED_KEYWORD], first, second) {
        return Incompatible;
    }
    if in_group(&[PRIVATE_KEYWORD, PROTECTED_KEYWORD, PUBLIC_KEYWORD, INTERNAL_KEYWORD], first, second) {
        return Incompatible;
    }
    if in_group(&[IN_KEYWORD, OUT_KEYWORD], first, second) {
        return Incompatible;
    }
    Compatible
}

const DEFAULT_VISIBILITY_TARGETS: &[KotlinTarget] = &[
    T::ClassOnly,
    T::Object,
    T::Interface,
    T::EnumClass,
    T::AnnotationClass,
    T::MemberFunction,
    T::CompanionMemberFunction,
    T::CompanionExtensionFunction,
    T::TopLevelFunction,
    T::PropertyGetter,
    T::PropertySetter,
    T::MemberProperty,
    T::CompanionMemberProperty,
    T::CompanionExtensionProperty,
    T::TopLevelProperty,
    T::Constructor,
    T::Typealias,
];

/// `possibleTargetPredicateMap[token]?.isAllowed(target)`; `None` when the token has no entry.
fn possible_target(token: SyntaxKind, target: KotlinTarget, lv: &LanguageVersionSettings) -> Option<bool> {
    let any = |ts: &[KotlinTarget]| ts.contains(&target);
    Some(match token {
        ENUM_KEYWORD => any(&[T::EnumClass]),
        ABSTRACT_KEYWORD | OPEN_KEYWORD => any(&[T::ClassOnly, T::LocalClass, T::Interface, T::MemberProperty, T::MemberFunction]),
        FINAL_KEYWORD => any(&[T::ClassOnly, T::LocalClass, T::EnumClass, T::Object, T::MemberProperty, T::MemberFunction]),
        SEALED_KEYWORD => any(&[T::ClassOnly, T::Interface]),
        INNER_KEYWORD => any(&[T::ClassOnly]),
        OVERRIDE_KEYWORD => any(&[T::MemberProperty, T::MemberFunction]),
        PRIVATE_KEYWORD | PUBLIC_KEYWORD | INTERNAL_KEYWORD => any(DEFAULT_VISIBILITY_TARGETS),
        PROTECTED_KEYWORD => any(&[
            T::ClassOnly,
            T::Object,
            T::Interface,
            T::EnumClass,
            T::AnnotationClass,
            T::MemberFunction,
            T::CompanionMemberFunction,
            T::PropertyGetter,
            T::PropertySetter,
            T::MemberProperty,
            T::CompanionMemberProperty,
            T::Constructor,
            T::Typealias,
        ]),
        IN_KEYWORD | OUT_KEYWORD => any(&[T::TypeParameter, T::TypeProjection]),
        REIFIED_KEYWORD => any(&[T::TypeParameter]),
        VARARG_KEYWORD => any(&[T::ValueParameter, T::PropertyParameter]),
        COMPANION_KEYWORD => any(&[T::Object, T::CompanionExtensionProperty, T::CompanionExtensionFunction]),
        LATEINIT_KEYWORD => any(&[T::MemberProperty, T::CompanionMemberProperty, T::CompanionExtensionProperty, T::TopLevelProperty, T::LocalVariable]),
        DATA_KEYWORD => any(&[T::ClassOnly, T::LocalClass, T::StandaloneObject]),
        INLINE_KEYWORD => {
            any(&[
                T::Function,
                T::MemberPropertyWithDelegate,
                T::MemberPropertyWithoutFieldOrDelegate,
                T::TopLevelProperty,
                T::CompanionExtensionProperty,
                T::PropertyGetter,
                T::PropertySetter,
                T::ClassOnly,
            ]) || (!supports(lv, features::ForbidInlineEnumEntries) && target == T::EnumEntry)
                || (!supports(lv, features::ProhibitInlineModifierOnPrimaryConstructorParameters) && target == T::PropertyParameter)
        }
        NOINLINE_KEYWORD => any(&[T::ValueParameter]),
        TAILREC_KEYWORD => any(&[T::Function]),
        SUSPEND_KEYWORD => any(&[
            T::MemberFunction,
            T::CompanionMemberFunction,
            T::CompanionExtensionFunction,
            T::TopLevelFunction,
            T::LocalFunction,
            T::AnonymousFunction,
        ]),
        EXTERNAL_KEYWORD => {
            any(&[
                T::Function,
                T::MemberPropertyWithBackingField,
                T::MemberPropertyWithDelegate,
                T::MemberPropertyWithoutFieldOrDelegate,
                T::TopLevelProperty,
                T::CompanionExtensionProperty,
                T::PropertyGetter,
                T::PropertySetter,
                T::Class,
            ]) || (!supports(lv, features::ForbidExternalEnumEntriesAndPrimaryConstructorProperties) && any(&[T::EnumEntry, T::PropertyParameter]))
        }
        ANNOTATION_KEYWORD => any(&[T::AnnotationClass]),
        CROSSINLINE_KEYWORD => any(&[T::ValueParameter]),
        CONST_KEYWORD => any(&[T::MemberProperty, T::CompanionMemberProperty, T::CompanionExtensionProperty, T::TopLevelProperty]),
        OPERATOR_KEYWORD | INFIX_KEYWORD => any(&[T::Function]),
        EXPECT_KEYWORD => any(&[
            T::TopLevelFunction,
            T::CompanionExtensionFunction,
            T::TopLevelProperty,
            T::CompanionExtensionProperty,
            T::ClassOnly,
            T::Object,
            T::Interface,
            T::EnumClass,
            T::AnnotationClass,
        ]),
        ACTUAL_KEYWORD => any(&[
            T::TopLevelFunction,
            T::CompanionExtensionFunction,
            T::MemberFunction,
            T::CompanionMemberFunction,
            T::TopLevelProperty,
            T::MemberProperty,
            T::CompanionMemberProperty,
            T::CompanionExtensionProperty,
            T::Constructor,
            T::ClassOnly,
            T::Object,
            T::Interface,
            T::EnumClass,
            T::AnnotationClass,
            T::Typealias,
        ]),
        FUN_KEYWORD => any(&[T::Interface]),
        VALUE_KEYWORD => any(&[T::ClassOnly]) || (supports(lv, features::FullValueClasses) && target == T::StandaloneObject),
        ERROR_KEYWORD => any(&[T::ClassOnly, T::Object]),
        _ => return None,
    })
}

/// `deprecatedTargetPredicateMap[token]?.isAllowed(target) == true`.
fn deprecated_target(token: SyntaxKind, target: KotlinTarget, lv: &LanguageVersionSettings) -> bool {
    match token {
        INLINE_KEYWORD => !supports(lv, features::ForbidInlineEnumEntries) && target == T::EnumEntry,
        EXTERNAL_KEYWORD => {
            !supports(lv, features::ForbidExternalEnumEntriesAndPrimaryConstructorProperties) && matches!(target, T::EnumEntry | T::PropertyParameter)
        }
        _ => false,
    }
}

/// `redundantTargetMap`.
fn redundant_target(token: SyntaxKind, target: KotlinTarget) -> bool {
    token == OPEN_KEYWORD && target == T::Interface
}

/// `possibleParentTargetPredicateMap[token]?.isAllowed(parent)`; `None` when the token has no
/// entry.
fn possible_parent(token: SyntaxKind, parent: KotlinTarget, lv: &LanguageVersionSettings) -> Option<bool> {
    let any = |ts: &[KotlinTarget]| ts.contains(&parent);
    Some(match token {
        INNER_KEYWORD => any(&[T::ClassOnly, T::LocalClass, T::EnumClass, T::EnumEntry]),
        OVERRIDE_KEYWORD => any(&[T::ClassOnly, T::LocalClass, T::Object, T::ObjectLiteral, T::Interface, T::EnumClass, T::EnumEntry]),
        PROTECTED_KEYWORD => any(&[T::ClassOnly, T::LocalClass, T::EnumClass, T::CompanionObject]),
        INTERNAL_KEYWORD => any(&[T::ClassOnly, T::LocalClass, T::Object, T::ObjectLiteral, T::EnumClass, T::EnumEntry, T::Interface, T::File]),
        PRIVATE_KEYWORD => any(&[T::ClassOnly, T::LocalClass, T::Object, T::ObjectLiteral, T::Interface, T::EnumClass, T::EnumEntry, T::File]),
        COMPANION_KEYWORD => {
            any(&[T::ClassOnly, T::Interface, T::EnumClass, T::AnnotationClass]) || (supports(lv, features::CompanionBlocksAndExtensions) && parent == T::File)
        }
        FINAL_KEYWORD => any(&[T::ClassOnly, T::LocalClass, T::Object, T::ObjectLiteral, T::EnumClass, T::EnumEntry, T::AnnotationClass, T::File]),
        VARARG_KEYWORD => any(&[T::Constructor, T::Function, T::Class]),
        _ => return None,
    })
}

struct Modifier {
    token: SyntaxKind,
    node: NodeId,
    /// `KtModifierKeywordToken.toString()`: the keyword.
    text: String,
}

impl Modifier {
    fn source(&self) -> Source {
        Source::real(Src(self.node.0))
    }
}

/// `FirModifierChecker`.
pub fn modifier_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    // Context parameters are checked separately.
    if let DeclKind::ValueParameter(p) = &d.decl.kind {
        if p.kind == ValueParameterKind::ContextParameter {
            return;
        }
    }
    let source = d.decl.source;
    if source.node.is_none() || !source.is_real() {
        return;
    }
    let tree = ctx.tree;
    let Some(list) = tree.first_child_of_kind(NodeId(source.node.0), MODIFIER_LIST) else { return };
    let modifiers = modifiers_of(tree, list);
    if modifiers.is_empty() {
        return;
    }
    // `getActualTargetList`: the backing field of a property without one (an abstract or
    // interface property) stands for its property.
    let property_without_field = match (&d.decl.kind, ctx.containing_declarations.last()) {
        (DeclKind::BackingField { .. }, Some(property)) => match (&property.decl.kind, property.symbol) {
            (DeclKind::Property(p), Some(crate::checkers::context::Sym::Callable(symbol))) => match symbol.data().status.get() {
                Some(status) if !crate::checkers::helpers::has_backing_field(ctx, property.arena, p, symbol, status) => Some(*property),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    };
    let actual_targets = match property_without_field {
        Some(property) => {
            let n = ctx.containing_declarations.len();
            let owner = n.checked_sub(2).and_then(|i| ctx.containing_declarations.get(i));
            let class_kind = owner.and_then(|c| match &c.decl.kind {
                DeclKind::Class(k) | DeclKind::AnonymousObject(k) => Some(k.class_kind),
                _ => None,
            });
            let property_pos = DeclPosition { is_member: class_kind.is_some(), in_annotation_class: class_kind == Some(ClassKind::AnnotationClass) };
            actual_target_list(tree, ctx.language(), property.arena, property.decl, &property_pos).default_targets
        }
        None => actual_target_list(tree, ctx.language(), d.arena, d.decl, &position(ctx)).default_targets,
    };
    let owner = match d.decl.kind {
        DeclKind::Class(_) => Owner::RegularClass,
        DeclKind::AnonymousObject(_) => Owner::AnonymousObject,
        _ => Owner::Other,
    };
    check_modifiers(ctx, &modifiers, &actual_targets, owner, closest_parent(ctx), reporter);
}

/// `FirModifierChecker` on the file (`FirFile` is a declaration): the modifiers of its package
/// directive.
pub fn package_modifier_checker(ctx: &CheckerContext<'_>, reporter: &mut Reporter<'_>) {
    let source = ctx.file.package_source;
    if source.node.is_none() || !source.is_real() {
        return;
    }
    let Some(list) = ctx.tree.first_child_of_kind(NodeId(source.node.0), MODIFIER_LIST) else { return };
    let modifiers = modifiers_of(ctx.tree, list);
    check_modifiers(ctx, &modifiers, targets::FILE_LIST, Owner::Other, None, reporter);
}

/// What `checkModifiers` asks of its owner.
#[derive(Clone, Copy, PartialEq)]
enum Owner {
    RegularClass,
    AnonymousObject,
    Other,
}

/// `source.getModifierList().modifiers`.
fn modifiers_of(tree: &ktrs_syntax::SyntaxTree, list: NodeId) -> Vec<Modifier> {
    tree.children(list)
        .filter(|c| {
            let k = tree.kind(*c);
            k.is_soft_keyword() || k == IN_KEYWORD || k == FUN_KEYWORD
        })
        .map(|node| Modifier { token: tree.kind(node), node, text: tree.node_text(node).to_string() })
        .collect()
}

/// `checkModifiers`.
fn check_modifiers(ctx: &CheckerContext<'_>, modifiers: &[Modifier], actual_targets: &[KotlinTarget], owner: Owner, parent: Option<Containing<'_>>, reporter: &mut Reporter<'_>) {
    let mut reported: Vec<NodeId> = Vec::new();
    let lv = ctx.language();
    let actual_parents = parent_targets(parent);
    for (second_index, second) in modifiers.iter().enumerate() {
        for first in &modifiers[..second_index] {
            check_compatibility_type(first, second, &mut reported, owner != Owner::Other, reporter);
        }
        if !reported.contains(&second.node) {
            if !check_target(lv, second, actual_targets, parent, reporter) || !check_parent(lv, second, actual_parents, owner == Owner::RegularClass, parent, reporter) {
                reported.push(second.node);
            }
        }
    }
}

/// `checkModifiersCompatibility(typeArgument)`: the modifier list of a type projection.
pub(crate) fn check_projection_modifiers_compatibility(ctx: &CheckerContext<'_>, projection: Source, reporter: &mut Reporter<'_>) {
    if projection.node.is_none() || !projection.is_real() {
        return;
    }
    let Some(list) = ctx.tree.first_child_of_kind(NodeId(projection.node.0), MODIFIER_LIST) else { return };
    let modifiers = modifiers_of(ctx.tree, list);
    let mut reported: Vec<NodeId> = Vec::new();
    for (second_index, second) in modifiers.iter().enumerate() {
        for first in &modifiers[..second_index] {
            check_compatibility_type(first, second, &mut reported, false, reporter);
        }
    }
}

/// Position facts of the declaration being checked.
fn position(ctx: &CheckerContext<'_>) -> DeclPosition {
    let owner = ctx.containing_declarations.last();
    let class_kind = owner.and_then(|c| match &c.decl.kind {
        DeclKind::Class(k) | DeclKind::AnonymousObject(k) => Some(k.class_kind),
        _ => None,
    });
    DeclPosition { is_member: class_kind.is_some(), in_annotation_class: class_kind == Some(ClassKind::AnnotationClass) }
}

/// `context.findClosest { !(primary constructor) && it !is FirPropertySymbol && real source }`.
fn closest_parent<'a>(ctx: &CheckerContext<'a>) -> Option<Containing<'a>> {
    ctx.containing_declarations
        .iter()
        .rev()
        .find(|c| {
            let primary = matches!(&c.decl.kind, DeclKind::Constructor(k) if k.is_primary);
            let property = matches!(&c.decl.kind, DeclKind::Property(_));
            !primary && !property && c.decl.source.is_real() && !c.decl.source.node.is_none()
        })
        .copied()
}

fn parent_targets(parent: Option<Containing<'_>>) -> &'static [KotlinTarget] {
    let Some(p) = parent else { return targets::FILE_LIST };
    match &p.decl.kind {
        DeclKind::AnonymousObject(_) => targets::LOCAL_CLASS_LIST,
        DeclKind::Class(c) => {
            targets::class_actual_targets(c.class_kind, p.decl.modifiers.has(Modifiers::INNER), p.decl.modifiers.has(Modifiers::COMPANION), c.is_local)
        }
        DeclKind::PropertyAccessor(a) => {
            if a.is_getter {
                targets::PROPERTY_GETTER_LIST
            } else {
                targets::PROPERTY_SETTER_LIST
            }
        }
        DeclKind::Function(_) | DeclKind::Constructor(_) | DeclKind::AnonymousFunction(_) => targets::FUNCTION_LIST,
        DeclKind::EnumEntry { .. } => targets::ENUM_ENTRY_LIST,
        _ => targets::FILE_LIST,
    }
}

fn first_or_this(ts: &[KotlinTarget]) -> String {
    ts.first().map(|t| t.description()).unwrap_or("this").to_string()
}

/// `checkCompatibilityType`.
fn check_compatibility_type(
    first: &Modifier,
    second: &Modifier,
    reported: &mut Vec<NodeId>,
    owner_is_class: bool,
    reporter: &mut Reporter<'_>,
) {
    let (ft, st) = (first.text.clone(), second.text.clone());
    let add = |n: NodeId, reported: &mut Vec<NodeId>| {
        if reported.contains(&n) {
            false
        } else {
            reported.push(n);
            true
        }
    };
    match compatibility(first.token, second.token) {
        Compatibility::Compatible => {}
        Compatibility::Repeated => {
            if add(second.node, reported) {
                reporter.report(second.source(), "REPEATED_MODIFIER", vec![st]);
            }
        }
        Compatibility::Redundant => reporter.report(second.source(), "REDUNDANT_MODIFIER", vec![st, ft]),
        Compatibility::ReverseRedundant => reporter.report(first.source(), "REDUNDANT_MODIFIER", vec![ft, st]),
        c @ (Compatibility::Incompatible | Compatibility::CompatibleForClassesOnly) => {
            if c == Compatibility::CompatibleForClassesOnly && owner_is_class {
                return;
            }
            if add(first.node, reported) {
                reporter.report(first.source(), "INCOMPATIBLE_MODIFIERS", vec![ft.clone(), st.clone()]);
            }
            if add(second.node, reported) {
                reporter.report(second.source(), "INCOMPATIBLE_MODIFIERS", vec![st, ft]);
            }
        }
    }
}

/// `checkTarget`.
fn check_target(lv: &LanguageVersionSettings, m: &Modifier, actual_targets: &[KotlinTarget], parent: Option<Containing<'_>>, reporter: &mut Reporter<'_>) -> bool {
    let text = m.text.clone();
    let wrong = actual_targets.iter().all(|t| possible_target(m.token, *t, lv) != Some(true));
    if wrong {
        reporter.report(m.source(), "WRONG_MODIFIER_TARGET", vec![text, first_or_this(actual_targets)]);
        return false;
    }
    let parent_is_regular_class = parent.is_some_and(|p| matches!(p.decl.kind, DeclKind::Class(_)));
    if parent_is_regular_class && m.token == EXPECT_KEYWORD {
        reporter.report(m.source(), "WRONG_MODIFIER_TARGET", vec![text, "nested class".to_string()]);
        return false;
    }
    if actual_targets.iter().any(|t| deprecated_target(m.token, *t, lv)) {
        reporter.report(m.source(), "DEPRECATED_MODIFIER_FOR_TARGET", vec![text, first_or_this(actual_targets)]);
    } else if actual_targets.iter().any(|t| redundant_target(m.token, *t)) {
        reporter.report(m.source(), "REDUNDANT_MODIFIER_FOR_TARGET", vec![text, first_or_this(actual_targets)]);
    }
    true
}

/// `checkParent`.
fn check_parent(
    lv: &LanguageVersionSettings,
    m: &Modifier,
    actual_parents: &[KotlinTarget],
    owner_is_regular_class: bool,
    parent: Option<Containing<'_>>,
    reporter: &mut Reporter<'_>,
) -> bool {
    let text = m.text.clone();
    if m.token == COMPANION_KEYWORD && owner_is_regular_class && actual_parents.contains(&T::File) {
        reporter.report(m.source(), "WRONG_MODIFIER_CONTAINING_DECLARATION", vec![text, first_or_this(actual_parents)]);
        return true;
    }
    // Companion block members are not modeled: `internal` is never allowed in interfaces.
    if m.token == INTERNAL_KEYWORD && actual_parents.contains(&T::Interface) {
        reporter.report(m.source(), "WRONG_MODIFIER_CONTAINING_DECLARATION", vec![text, first_or_this(actual_parents)]);
        return true;
    }
    if m.token == PROTECTED_KEYWORD {
        if let Some(p) = parent {
            if let DeclKind::Class(_) | DeclKind::AnonymousObject(_) = p.decl.kind {
                let modality_final = p.decl.modifiers.has(Modifiers::FINAL)
                    || !(p.decl.modifiers.has(Modifiers::OPEN) || p.decl.modifiers.has(Modifiers::ABSTRACT) || p.decl.modifiers.has(Modifiers::SEALED));
                let is_final = match p.symbol {
                    Some(crate::checkers::context::Sym::Class(c)) => c.data().status.get().map(|s| s.modality == ktrs_sema::hir::Modality::Final).unwrap_or(modality_final),
                    _ => modality_final,
                };
                if is_final && p.decl.modifiers.has(Modifiers::EXPECT) {
                    reporter.report(m.source(), "WRONG_MODIFIER_CONTAINING_DECLARATION", vec![text.clone(), "final expect class".to_string()]);
                }
            }
        }
    }
    let Some(_) = possible_parent(m.token, T::File, lv) else { return true };
    if actual_parents.iter().any(|p| possible_parent(m.token, *p, lv) == Some(true)) {
        return true;
    }
    reporter.report(m.source(), "WRONG_MODIFIER_CONTAINING_DECLARATION", vec![text, first_or_this(actual_parents)]);
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compatibility_table() {
        assert_eq!(compatibility(PRIVATE_KEYWORD, PUBLIC_KEYWORD), Compatibility::Incompatible);
        assert_eq!(compatibility(ABSTRACT_KEYWORD, OPEN_KEYWORD), Compatibility::Redundant);
        assert_eq!(compatibility(OPEN_KEYWORD, ABSTRACT_KEYWORD), Compatibility::ReverseRedundant);
        assert_eq!(compatibility(SEALED_KEYWORD, ABSTRACT_KEYWORD), Compatibility::Redundant);
        assert_eq!(compatibility(PRIVATE_KEYWORD, OPEN_KEYWORD), Compatibility::CompatibleForClassesOnly);
        assert_eq!(compatibility(DATA_KEYWORD, OPEN_KEYWORD), Compatibility::Incompatible);
        assert_eq!(compatibility(INLINE_KEYWORD, VALUE_KEYWORD), Compatibility::Incompatible);
        assert_eq!(compatibility(OVERRIDE_KEYWORD, OPEN_KEYWORD), Compatibility::Compatible);
        assert_eq!(compatibility(FINAL_KEYWORD, FINAL_KEYWORD), Compatibility::Repeated);
    }
}
