//! PSI helpers shared by the comment rules: Kotlin's psiUtil `isPublic` (which treats local
//! declarations as non-public), `KtPsiUtil.isLocal`, `nameAsSafeName`, and detekt's
//! `isPublicInherited` (detekt-rules-comments/src/main/kotlin/dev/detekt/rules/comments/internal/Traversing.kt,
//! Copyright detekt contributors, Apache License 2.0; modified: translated to Rust).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::psi::Psi;
use crate::rule::FileContext;

/// psiUtil `KtModifierListOwner.isPublic`: not local, and no visibility modifier or `public`.
/// (`Psi::is_public` lacks the locality check.)
pub fn is_public(t: &SyntaxTree, id: NodeId) -> bool {
    if is_declaration_local(t, id) {
        return false;
    }
    let visibility = t.modifier_list(id).and_then(|ml| {
        t.children(ml).find(|c| matches!(t.kind(*c), PUBLIC_KEYWORD | PRIVATE_KEYWORD | PROTECTED_KEYWORD | INTERNAL_KEYWORD))
    });
    visibility.is_none_or(|v| t.kind(v) == PUBLIC_KEYWORD)
}

/// detekt `isPublicNotOverridden(considerProtectedAsPublic)` with psiUtil `isPublic`.
pub fn is_public_not_overridden(t: &SyntaxTree, id: NodeId, consider_protected_as_public: bool) -> bool {
    (is_public(t, id) || consider_protected_as_public && t.is_protected(id)) && !t.is_override(id)
}

/// detekt `KtNamedDeclaration.isPublicInherited(considerProtectedAsPublic)`: every containing
/// class or object is public (or protected, if so configured).
pub fn is_public_inherited(t: &SyntaxTree, id: NodeId, consider_protected_as_public: bool) -> bool {
    let mut class = t.containing_class_or_object(id);
    while let Some(c) = class {
        if !is_public(t, c) && !(consider_protected_as_public && t.is_protected(c)) {
            return false;
        }
        class = t.containing_class_or_object(c);
    }
    true
}

/// `KtNamedDeclaration.nameAsSafeName.asString()`.
pub fn name_as_safe_name(t: &SyntaxTree, id: NodeId) -> &str {
    let name = match t.kind(id) {
        SECONDARY_CONSTRUCTOR | PRIMARY_CONSTRUCTOR => t.containing_class_or_object(id).and_then(|c| t.name(c)),
        // An unnamed companion object is named `Companion`.
        OBJECT_DECLARATION if t.name_identifier(id).is_none() && t.is_companion(id) => Some("Companion"),
        _ => t.name(id),
    };
    name.unwrap_or("<no name provided>")
}

/// `Entity.atName(declaration)`: the name identifier (constructors have none) or the declaration.
pub fn report_at_name(ctx: &mut FileContext<'_>, decl: NodeId, message: String) {
    let t = ctx.tree;
    let ident = match t.kind(decl) {
        SECONDARY_CONSTRUCTOR | PRIMARY_CONSTRUCTOR => None,
        _ => t.name_identifier(decl),
    };
    let n = t.node(ident.unwrap_or(decl));
    ctx.report_range(decl, n.start, n.end, message);
}

/// `KtProperty.isLocal()`: neither top level nor a member of a class or script.
pub fn is_local_property(t: &SyntaxTree, property: NodeId) -> bool {
    !matches!(t.parent(property).map(|p| t.kind(p)), Some(KT_FILE | CLASS_BODY)) && !is_script_level(t, property)
}

/// `KtNamedFunction.isLocal()`.
fn is_local_function(t: &SyntaxTree, function: NodeId) -> bool {
    !matches!(t.parent(function).map(|p| t.kind(p)), None | Some(KT_FILE | CLASS_BODY)) && !is_script_level(t, function)
}

/// A statement of a script's block.
fn is_script_level(t: &SyntaxTree, id: NodeId) -> bool {
    t.parent(id).is_some_and(|p| t.kind(p) == BLOCK && t.parent(p).is_some_and(|s| t.kind(s) == SCRIPT))
}

fn is_function(kind: ktrs_syntax::kind::SyntaxKind) -> bool {
    matches!(kind, FUN | FUNCTION_LITERAL | PRIMARY_CONSTRUCTOR | SECONDARY_CONSTRUCTOR)
}

/// `KtPsiUtil.isMemberOfObjectExpression`.
fn is_member_of_object_expression(t: &SyntaxTree, decl: NodeId) -> bool {
    let Some(body) = t.parent(decl).filter(|p| t.kind(*p) == CLASS_BODY) else { return false };
    let Some(object) = t.parent(body).filter(|o| t.kind(*o) == OBJECT_DECLARATION) else { return false };
    t.parent(object).is_some_and(|l| t.kind(l) == OBJECT_LITERAL)
}

/// `KtPsiUtil.isLocal(declaration)` (`getEnclosingElementForLocalDeclaration(declaration, true) != null`).
pub fn is_declaration_local(t: &SyntaxTree, decl: NodeId) -> bool {
    let mut decl = decl;
    match t.kind(decl) {
        TYPE_PARAMETER => match t.ancestors(decl).find(|a| crate::psi::is_named_declaration(t.kind(*a))) {
            Some(owner) => decl = owner,
            None => return false,
        },
        VALUE_PARAMETER => {
            if t.ancestors(decl).any(|a| t.kind(a) == FUNCTION_TYPE) {
                return true;
            }
            let parent = t.parent(decl);
            let owner = parent.and_then(|p| t.parent(p));
            if t.has_val_or_var(decl) && owner.is_some_and(|o| t.kind(o) == PRIMARY_CONSTRUCTOR) {
                return match owner.and_then(|o| t.parent(o)) {
                    Some(class) => is_declaration_local(t, class),
                    None => false,
                };
            }
            if parent.is_some_and(|p| t.kind(p) != FOR) && owner.is_some_and(|o| t.kind(o) == FUN) {
                decl = owner.unwrap_or(decl);
            }
        }
        _ => {}
    }
    let is_non_local_callable = match t.kind(decl) {
        PROPERTY => !is_local_property(t, decl),
        FUN => !is_local_function(t, decl),
        _ => false,
    };
    let mut current = t.parent(decl);
    while let Some(cur) = current {
        let kind = t.kind(cur);
        if kind == KT_FILE {
            return false;
        }
        let parent = t.parent(cur);
        let parent_kind = parent.map(|p| t.kind(p));
        if parent_kind == Some(SCRIPT) {
            return false;
        }
        if kind == CLASS_INITIALIZER {
            return true;
        }
        if kind == PROPERTY || is_function(kind) {
            match parent_kind {
                Some(KT_FILE) => return true,
                Some(CLASS_BODY) if !is_member_of_object_expression(t, cur) => return true,
                Some(BLOCK) if parent.and_then(|p| t.parent(p)).is_some_and(|g| t.kind(g) == SCRIPT) => return true,
                _ => {}
            }
        }
        if kind == VALUE_PARAMETER {
            return true;
        }
        if kind == VALUE_ARGUMENT && !is_non_local_callable {
            return true;
        }
        if kind == BLOCK && (!is_non_local_callable || parent_kind != Some(FUNCTION_LITERAL)) {
            return true;
        }
        if matches!(kind, DELEGATED_SUPER_TYPE_ENTRY | SUPER_TYPE_CALL_ENTRY) {
            let grand = parent.and_then(|p| t.parent(p));
            if let Some(g) = grand.filter(|g| matches!(t.kind(*g), CLASS | OBJECT_DECLARATION | ENUM_ENTRY)) {
                if t.parent(g).is_none_or(|gp| t.kind(gp) != OBJECT_LITERAL) {
                    return true;
                }
            }
        }
        // An enum entry body is an anonymous object, so its members are local.
        if kind == CLASS_BODY && parent_kind == Some(ENUM_ENTRY) {
            return true;
        }
        current = parent;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(t: &SyntaxTree, kind: ktrs_syntax::kind::SyntaxKind, name: &str) -> NodeId {
        (0..t.len() as u32).map(NodeId).find(|n| t.kind(*n) == kind && t.name(*n) == Some(name)).unwrap()
    }

    #[test]
    fn locality() {
        let code = "class A { val p = 1\n fun f(x: Int) { val l = 1\n class L } }\nval o = object { fun g() {} }\nfun top() {}";
        let t = ktrs_syntax::parse_file(code);
        assert!(!is_declaration_local(&t, find(&t, PROPERTY, "p")));
        assert!(!is_declaration_local(&t, find(&t, FUN, "f")));
        assert!(!is_declaration_local(&t, find(&t, VALUE_PARAMETER, "x")));
        assert!(is_declaration_local(&t, find(&t, PROPERTY, "l")));
        assert!(is_declaration_local(&t, find(&t, CLASS, "L")));
        assert!(is_declaration_local(&t, find(&t, FUN, "g")));
        assert!(!is_declaration_local(&t, find(&t, FUN, "top")));
    }
}
