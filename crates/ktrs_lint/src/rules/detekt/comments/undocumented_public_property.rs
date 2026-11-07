//! Port of detekt-rules-comments/src/main/kotlin/dev/detekt/rules/comments/UndocumentedPublicProperty.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::kdoc::doc_comment;
use super::util::{is_local_property, is_public, is_public_inherited, is_public_not_overridden, name_as_safe_name, report_at_name};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UndocumentedPublicProperty",
            rule_set: "comments",
            description: "Public properties require documentation.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(UndocumentedPublicProperty {
                meta: meta.clone(),
                search_protected_property: config.bool_or("searchProtectedProperty", false),
                ignore_enum_entries: config.bool_or("ignoreEnumEntries", false),
            })
        },
    }
}

struct UndocumentedPublicProperty {
    meta: RuleMeta,
    search_protected_property: bool,
    ignore_enum_entries: bool,
}

/// Text of the KDoc of the declaration's containing class or object.
fn class_comment(t: &SyntaxTree, decl: NodeId) -> Option<&str> {
    t.containing_class_or_object(decl).and_then(|c| doc_comment(t, c)).map(|d| t.node_text(d))
}

/// `isUndocumented(comment)`: no class comment, or it does not mention the declaration.
fn is_undocumented(t: &SyntaxTree, decl: NodeId, comment: Option<&str>) -> bool {
    let Some(comment) = comment else { return true };
    let name = name_as_safe_name(t, decl);
    !comment.contains(&format!("[{name}]")) && !comment.contains(&format!("@property {name}")) && !comment.contains(&format!("@param {name}"))
}

fn report(ctx: &mut FileContext<'_>, decl: NodeId) {
    let message = format!("The property {} is missing documentation.", name_as_safe_name(ctx.tree, decl));
    report_at_name(ctx, decl, message);
}

impl Rule for UndocumentedPublicProperty {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        let protected = self.search_protected_property;
        for &ctor in ctx.nodes(PRIMARY_CONSTRUCTOR) {
            if !is_public_inherited(t, ctor, false) {
                continue;
            }
            let comment = class_comment(t, ctor);
            for p in t.value_parameters(ctor) {
                if is_public_not_overridden(t, p, false)
                    && t.has_val_or_var(p)
                    && is_undocumented(t, p, comment)
                    && doc_comment(t, p).is_none()
                {
                    report(ctx, p);
                }
            }
        }
        for &p in ctx.nodes(PROPERTY) {
            if !is_public_inherited(t, p, protected) || is_local_property(t, p) || doc_comment(t, p).is_some() {
                continue;
            }
            let top_level_or_in_public_class =
                t.is_top_level(p) || t.containing_class_or_object(p).is_some_and(|c| is_public(t, c));
            if top_level_or_in_public_class && is_public_not_overridden(t, p, protected) && is_undocumented(t, p, class_comment(t, p)) {
                report(ctx, p);
            }
        }
        if !self.ignore_enum_entries {
            for &e in ctx.nodes(ENUM_ENTRY) {
                if is_public_inherited(t, e, protected) && doc_comment(t, e).is_none() {
                    report(ctx, e);
                }
            }
        }
    }
}

// Port of detekt-rules-comments/src/test/kotlin/dev/detekt/rules/comments/UndocumentedPublicPropertySpec.kt
#[cfg(test)]
mod tests {
    use crate::count_case;
    use crate::rules::detekt::test_util::{lint, starts, trim_indent};

    count_case!(reports_undocumented_public_property, "", "val a = 1", 1);
    count_case!(reports_undocumented_public_property_in_objects, "", r#"
        object Test {
            val a = 1
        }
    "#, 1);
    count_case!(reports_undocumented_public_property_in_nested_objects, "", r#"
        class Test {
            object NestedTest {
                val a = 1
            }
        }
    "#, 1);
    count_case!(reports_undocumented_public_properties_in_companion_object, "", r#"
        class Test {
            companion object {
                val a = 1
                public val b = 1
            }
        }
    "#, 2);
    count_case!(reports_undocumented_public_property_in_an_interface, "", r#"
        interface Test {
            val a: Int
        }
    "#, 1);
    count_case!(reports_undocumented_public_properties_in_a_primary_constructor, "", "class Test(val a: Int)", 1);
    count_case!(reports_undocumented_public_property_in_a_primary_constructor, "", "/* comment */ class Test(val a: Int)", 1);
    count_case!(does_not_report_documented_public_property, "", r#"
        /**
         * Comment
         */
        val a = 1
    "#, 0);
    count_case!(does_not_report_documented_public_property_in_class, "", r#"
        class Test {
            /**
             * Comment
             */
            val a = 1
        }
    "#, 0);
    count_case!(does_not_report_undocumented_public_and_overridden_property_in_class, "", r#"
        interface I {
            /**
             * Comment
             */
            val a: Int
        }

        class Test : I {
            override val a = 1
        }
    "#, 0);
    count_case!(does_not_report_undocumented_internal_and_private_property, "", r#"
        class Test {
            internal val a = 1
            private val b = 1
        }
    "#, 0);
    count_case!(does_not_report_local_variables, "", r#"
        fun commented(x: Int) {
            var a = x
        }
    "#, 0);
    count_case!(does_not_report_public_properties_in_internal_class, "", r#"
        internal class NoComments {
            public val a = 1
            val b = 1
        }
    "#, 0);
    count_case!(does_not_report_public_properties_in_private_class, "", r#"
        private class NoComments {
            public val a = 1
            val b = 1
        }
    "#, 0);
    count_case!(does_not_report_properties_in_a_secondary_constructor, "", r#"
        class Test() {
            constructor(a: Int) : this()
        }
    "#, 0);
    count_case!(does_not_report_undocumented_non_public_properties_in_a_primary_constructor, "", r#"
        class Test1(internal val a: Int)
        class Test2(b: Int)
    "#, 0);
    count_case!(does_not_report_undocumented_public_properties_in_a_primary_constructor_for_an_internal_class, "", "internal class Test(val a: Int)", 0);
    count_case!(does_not_report_documented_public_properties_in_a_primary_constructor, "", r#"
        /**
         * @property a int1
         * [b] int2
         * @property [c] int3
         * @param d int4
         */
        class Test(
            val a: Int,
            val b: Int,
            val c: Int,
            val d: Int,
            /**
             * Some docs.
             */
            val e: Int
        )
    "#, 0);
    count_case!(does_not_report_undocumented_public_properties_in_private_object, "", r#"
        private object Test {
            val a = 1
        }
    "#, 0);
    const PROTECTED: &str = r#"
        open class Test {
            protected val a = 1
        }
    "#;
    count_case!(does_not_report_undocumented_protected_properties_by_default, "", PROTECTED, 0);
    count_case!(reports_undocumented_protected_properties_if_configured, "searchProtectedProperty: true", PROTECTED, 1);
    count_case!(does_not_report_documented_class_property_at_header, "", r#"
        /**
         * Class description
         *
         * @property bar Property description
         */
        class Foo {
            val bar = 2
        }
    "#, 0);
    count_case!(does_not_report_documented_object_property_at_header, "", r#"
        /**
         * Class description
         *
         * @property bar Property description
         */
        object Foo {
            val bar = 2
        }
    "#, 0);
    count_case!(nested_reports_undocumented_public_properties_in_nested_classes, "", r#"
        class Outer {
            class Inner {
                val i = 0

                class InnerInner {
                    val ii = 0
                }
            }
        }
    "#, 2);
    count_case!(nested_reports_undocumented_public_properties_in_inner_classes, "", r#"
        class Outer {
            inner class Inner {
                val i = 0
            }
        }
    "#, 1);
    count_case!(nested_reports_undocumented_public_properties_in_classes_nested_in_objects, "", r#"
        object Outer {
            class Inner {
                val i = 0
            }
        }
    "#, 1);

    #[test]
    fn nested_reports_undocumented_public_properties_in_inner_class_when_outer_class_property_is_documented() {
        let code = trim_indent(
            r#"
            /**
             * Class description
             *
             * @property bar Property description
             */
            class Foo {
                val bar: Int = 0
                class inner {
                    val bar: Int = 0
                }
            }
            "#,
        );
        assert_eq!(starts(&lint(super::provider(), &code)), vec![(9, 13)]);
    }

    #[test]
    fn nested_reports_undocumented_public_properties_in_outer_class_when_inner_class_property_is_documented() {
        let code = trim_indent(
            r#"
            class Foo {
                val bar: Int = 0
                /**
                 * Class description
                 *
                 * @property bar Property description
                 */
                class inner {
                    val bar: Int = 0
                }
            }
            "#,
        );
        assert_eq!(starts(&lint(super::provider(), &code)), vec![(2, 9)]);
    }

    count_case!(nested_does_not_report_undocumented_and_non_public_properties_in_nested_classes, "", r#"
        internal class Outer {
            class Inner {
                val i = 0
            }
        }
    "#, 0);
    count_case!(nested_does_not_report_undocumented_and_non_public_properties_in_inner_classes, "", r#"
        internal class Outer {
            inner class Inner {
                val i = 0
            }
        }
    "#, 0);
    count_case!(ctor_reports_undocumented_public_properties_in_nested_classes, "", r#"
        class Outer(val a: Int) {
            class Inner(val b: Int) {
                class InnerInner(val c: Int)
            }
        }
    "#, 3);
    count_case!(ctor_reports_undocumented_public_properties_in_inner_classes, "", r#"
        class Outer(val a: Int) {
            inner class Inner(val b: Int)
        }
    "#, 2);
    count_case!(ctor_reports_undocumented_public_properties_in_classes_nested_in_objects, "", r#"
        object Outer {
            class Inner(val a: Int)
        }
    "#, 1);
    count_case!(ctor_does_not_report_undocumented_and_non_public_properties_in_nested_classes, "", r#"
        internal class Outer(val a: Int) {
            class Inner(val b: Int)
        }
    "#, 0);
    count_case!(ctor_does_not_report_undocumented_and_non_public_properties_in_inner_classes, "", r#"
        internal class Outer(val a: Int) {
            inner class Inner(val b: Int)
        }
    "#, 0);
    count_case!(enum_does_report_undocumented_enum_entries_in_public_enum, "", r#"
        /**
        * This is PublicEnum
        */
        enum class PublicEnum {
            Foo,
            Bar,
        }
    "#, 2);
    count_case!(enum_does_not_report_undocumented_enum_entries_in_public_enum_when_config_is_false, "ignoreEnumEntries: true", r#"
        /**
        * This is PublicEnum but name is self explanatory
        */
        enum class YearType {
            NonLeapYear,
            LeapYear,
        }
    "#, 0);
    count_case!(enum_does_not_report_documented_enum_entries_in_public_enum, "", r#"
        /**
        * This is PublicEnum
        */
        enum class PrivateEnum {
            /**
            * This is For
            */
            Foo,
            /**
            * This is Bar
            */
            Bar,
        }
    "#, 0);
    count_case!(enum_does_not_report_undocumented_enum_entries_in_private_and_internal_enum, "", r#"
        /**
        * This is PrivateEnum
        */
        private enum class PrivateEnum {
            Foo,
            Bar,
        }
        /**
        * This is InternalEnum
        */
        internal enum class InternalEnum {
            Foo,
            Bar,
        }
    "#, 0);
}
