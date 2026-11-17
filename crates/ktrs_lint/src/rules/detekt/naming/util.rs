//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/util/ExcludeClass.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust;
//! plus the Kotlin PSI accessors the naming rules rely on.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::psi::{unquote, Psi};
use crate::rules::detekt::common::JavaRegex;

/// `KtClassOrObject.name`: the identifier, or `Companion` for an unnamed companion object.
pub fn class_or_object_name(t: &SyntaxTree, id: NodeId) -> Option<&str> {
    t.name(id).or_else(|| (t.kind(id) == OBJECT_DECLARATION && t.is_companion(id) && !t.is_top_level(id)).then_some("Companion"))
}

/// `isContainingExcludedClassOrObject(pattern)`: psiUtil `containingClassOrObject?.name` matches.
pub fn is_containing_excluded_class_or_object(t: &SyntaxTree, decl: NodeId, pattern: &JavaRegex) -> bool {
    t.containing_class_or_object(decl).and_then(|c| class_or_object_name(t, c)).is_some_and(|n| pattern.matches(n))
}

/// `isContainingExcludedClass(pattern)`: psiUtil `containingClass()` (closest enclosing `KtClass`,
/// which includes enum entries but not objects) has a matching name.
pub fn is_containing_excluded_class(t: &SyntaxTree, decl: NodeId, pattern: &JavaRegex) -> bool {
    t.strict_parent_of_kinds(decl, &[CLASS, ENUM_ENTRY]).and_then(|c| t.name(c)).is_some_and(|n| pattern.matches(n))
}

/// `KtParameter.ownerFunction`: the `KtDeclarationWithBody` owning the parameter list (named or
/// anonymous function, function literal, constructor, property accessor); `None` for
/// parameters of function types, catch clauses, etc.
pub fn owner_function(t: &SyntaxTree, param: NodeId) -> Option<NodeId> {
    let list = t.parent(param).filter(|l| t.kind(*l) == VALUE_PARAMETER_LIST)?;
    t.parent(list)
        .filter(|o| matches!(t.kind(*o), FUN | FUNCTION_LITERAL | PRIMARY_CONSTRUCTOR | SECONDARY_CONSTRUCTOR | PROPERTY_ACCESSOR))
}

/// `KtPackageDirective.qualifiedName`: the referenced names of the package expression joined by
/// dots (empty for the root package).
pub fn package_qualified_name(t: &SyntaxTree, directive: NodeId) -> String {
    let mut name = String::new();
    for r in t.descendants_of_kind(directive, REFERENCE_EXPRESSION) {
        let Some(ident) = t.first_child_of_kind(r, IDENTIFIER) else { continue };
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(unquote(t.node_text(ident)));
    }
    name
}

/// Kotlin `String.length` (UTF-16 code units).
pub fn kotlin_length(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Report at the declaration's name identifier (`Entity.atName`).
pub fn name_range(t: &SyntaxTree, decl: NodeId) -> (u32, u32) {
    let n = t.node(t.name_or_self(decl));
    (n.start, n.end)
}

/// Whether a rule whose `visitClassOrObject` does not call super (`ClassNaming`,
/// `ForbiddenClassName`) visits `class`: it has no enclosing class or object, whose override
/// returned without visiting its body.
pub fn visited_without_super(t: &SyntaxTree, class: NodeId) -> bool {
    !t.ancestors(class).any(|a| matches!(t.kind(a), CLASS | OBJECT_DECLARATION | ENUM_ENTRY))
}
