//! Port of detekt-rules-comments/src/main/kotlin/dev/detekt/rules/comments/KDocReferencesNonPublicProperty.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};
use rustc_hash::FxHashSet;

use super::kdoc::doc_comment;
use super::util::{is_public, name_as_safe_name, report_at_name};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "KDocReferencesNonPublicProperty",
            rule_set: "comments",
            description: "KDoc comments should not refer to non-public properties.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(KDocReferencesNonPublicProperty { meta: meta.clone() }),
    }
}

struct KDocReferencesNonPublicProperty {
    meta: RuleMeta,
}

/// Node kinds whose visit reaches detekt's `visitNamedDeclaration` (constructors go through
/// `visitDeclaration` instead).
fn visits_named_declaration(kind: ktrs_syntax::SyntaxKind) -> bool {
    matches!(
        kind,
        CLASS | OBJECT_DECLARATION | FUN | PROPERTY | TYPEALIAS | ENUM_ENTRY | VALUE_PARAMETER | TYPE_PARAMETER | DESTRUCTURING_DECLARATION_ENTRY
    )
}

/// `isNonPublicInherited()`: not public/protected, or inside a non-public object (chain of objects).
fn is_non_public_inherited(t: &SyntaxTree, decl: NodeId) -> bool {
    if !is_public(t, decl) && !t.is_protected(decl) {
        return true;
    }
    let mut class = t.containing_class_or_object(decl);
    while let Some(c) = class.filter(|c| t.kind(*c) == OBJECT_DECLARATION) {
        if !is_public(t, c) {
            return true;
        }
        class = t.containing_class_or_object(c);
    }
    false
}

/// `qualifiedName()`: the name prefixed by the names of enclosing objects.
fn qualified_name(t: &SyntaxTree, decl: NodeId) -> String {
    let mut name = name_as_safe_name(t, decl).to_owned();
    let mut class = t.containing_class_or_object(decl);
    while let Some(c) = class.filter(|c| t.kind(*c) == OBJECT_DECLARATION) {
        name = format!("{}.{name}", name_as_safe_name(t, c));
        class = t.containing_class_or_object(c);
    }
    name
}

impl Rule for KDocReferencesNonPublicProperty {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // detekt registers every named declaration with its *topmost* enclosing KtClass and checks a
        // class after visiting it; only topmost classes can therefore have registered properties.
        for &class in ctx.nodes(CLASS) {
            if t.ancestors(class).any(|a| matches!(t.kind(a), CLASS | ENUM_ENTRY)) {
                continue;
            }
            let Some(comment) = doc_comment(t, class).map(|d| t.node_text(d)) else { continue };
            let mut public_names = FxHashSet::default();
            let mut private_properties = Vec::new();
            for d in t.descendants(class).filter(|d| visits_named_declaration(t.kind(*d))) {
                if is_non_public_inherited(t, d) {
                    // Constructor parameters are never treated as private properties.
                    if t.kind(d) == PROPERTY {
                        private_properties.push(d);
                    }
                } else {
                    public_names.insert(qualified_name(t, d));
                }
            }
            for p in private_properties {
                let qualified = qualified_name(t, p);
                if !public_names.contains(&qualified)
                    && comment.contains(&format!("[{qualified}]"))
                    && !comment.contains(&format!("[{qualified}]["))
                {
                    let message = format!(
                        "The property {} is non-public and should not be referenced from KDoc comments.",
                        name_as_safe_name(t, p)
                    );
                    report_at_name(ctx, p, message);
                }
            }
        }
    }
}

// Port of detekt-rules-comments/src/test/kotlin/dev/detekt/rules/comments/KDocReferencesNonPublicPropertySpec.kt
#[cfg(test)]
mod tests {
    use crate::count_case;

    count_case!(reports_referenced_non_public_properties, "", r#"
        /**
         * Comment
         * [prop1] - non-public property
         * [prop2] - public property
         */
        class Test {
            private val nonReferencedProp = 0
            private val prop1 = 0
            val prop2 = 0
        }
    "#, 1);
    count_case!(does_not_report_referenced_non_public_properties_in_primary_constructor, "", r#"
        /**
         * Comment
         * [prop1] - non-public property
         * [prop2] - public property
         */
        class Test(
            private val nonReferencedProp: Int = 0,
            private val prop1: Int = 0,
            val prop2: Int = 0,
        )
    "#, 0);
    count_case!(reports_referenced_non_public_properties_in_private_class, "", r#"
        /**
         * Comment
         * [prop1] - non-public property
         * [prop2] - public property
         */
        private class Test {
            private val nonReferencedProp = 0
            private val prop1 = 0
            val prop2 = 0
        }
    "#, 1);
    count_case!(reports_referenced_non_public_properties_in_nested_objects, "", r#"
        /**
         * Comment
         * [prop1] - non-public property
         * [A.prop2] - non-public property
         * [A.B.prop3] - non-public property
         * [A.C.prop4] - non-public property
         */
        class Test {
            private val prop1 = 0

            object A {
                private val nonReferencedProp = 0
                private val prop2 = 0

                private object B {
                    val prop3 = 0
                }
                object C {
                    private val prop4 = 0
                }
            }
        }
    "#, 4);
    count_case!(does_not_report_properties_with_no_kdoc, "", r#"
        class Test {
            private val prop1 = 0
            val prop2 = 0
        }
    "#, 0);
    count_case!(does_not_report_properties_with_empty_comments, "", r#"
        /**
         */
        class Test {
            private val prop1 = 0
            val prop2 = 0
        }
    "#, 0);
    count_case!(does_not_report_properties_not_enclosed_in_a_class, "", r#"
        /**
         * [prop1]
         * [prop2]
         */
        private val prop1 = 0
        val prop2 = 0
    "#, 0);
    count_case!(does_not_report_referenced_public_properties_in_nested_objects, "", r#"
        /**
         * Comment
         * [prop1] - public property
         * [A.B.prop2] - public property
         * [C.prop3] - public property
         */
        open class Test {
            protected val prop1 = 0
            object A {
                object B {
                    val nonReferencedProp = 0
                    val prop2 = 0
                }
            }
            object C {
                val prop3 = 0
            }
        }
    "#, 0);
    count_case!(does_not_report_local_variable_with_the_same_name_as_a_public_property, "", r#"
        /**
         * [prop] - public property
         */
        class Test {
            val prop: String = ""

            fun foo(): Int {
                val prop = 0
                return prop
            }

            companion object {
                fun foo(): Int {
                    val prop = 0
                    return prop
                }
            }
        }
    "#, 0);
    count_case!(does_not_report_local_variable_with_the_same_name_as_a_public_constructor_property, "", r#"
        /**
         * [prop] - public property
         */
        class Test(val prop: String) {
            fun foo(): Int {
                val prop = 0
                return prop
            }

            companion object {
                fun foo(): Int {
                    val prop = 0
                    return prop
                }
            }
        }
    "#, 0);
    count_case!(does_not_report_public_function_when_same_named_private_var_is_present_6162, "", r#"
        /**
         * [peek] - public fun
         * [Inner.innerPeek] - public fun
         * [Object.objectPeek] - public fun
         */
        class Test {
            private var peek: Int = 0
            private var innerPeek: Int = 0
            private var objectPeek: Int = 0
            private var companionPeek: Int = 0
            fun peek() = 0
            inner class Inner {
                fun innerPeek() = 0
            }
            object Object {
                fun objectPeek() = 0
            }
        }
    "#, 0);
    count_case!(does_not_report_when_ref_is_used_with_same_name_as_private_property_8893, "", r#"
        import java.util.LinkedList
        /**
         * This is a wrapper which internally maintains a [list][LinkedList] variable
         */
        class Test {
            private var list: LinkedList<Int>? = null
        }
    "#, 0);
    count_case!(does_not_report_when_ref_is_used_with_fully_qualified_name_same_as_private_property, "", r#"
        /**
         * This is a wrapper which internally maintains a [list][java.util.LinkedList] variable
         */
        class Test {
            private var list: java.util.LinkedList<Int>? = null
        }
    "#, 0);
}
