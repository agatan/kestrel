//! Port of detekt-rules-comments/src/main/kotlin/dev/detekt/rules/comments/UndocumentedPublicClass.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::kdoc::doc_comment;
use super::util::{is_declaration_local, is_public, is_public_inherited, is_public_not_overridden, name_as_safe_name, report_at_name};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UndocumentedPublicClass",
            rule_set: "comments",
            description: "Public classes, interfaces and objects require documentation.",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(UndocumentedPublicClass {
                meta: meta.clone(),
                search_in_nested_class: config.bool_or("searchInNestedClass", true),
                search_in_inner_class: config.bool_or("searchInInnerClass", true),
                search_in_inner_object: config.bool_or("searchInInnerObject", true),
                search_in_inner_interface: config.bool_or("searchInInnerInterface", true),
                search_in_protected_class: config.bool_or("searchInProtectedClass", false),
                ignore_default_companion_object: config.bool_or("ignoreDefaultCompanionObject", false),
            })
        },
    }
}

struct UndocumentedPublicClass {
    meta: RuleMeta,
    search_in_nested_class: bool,
    search_in_inner_class: bool,
    search_in_inner_object: bool,
    search_in_inner_interface: bool,
    search_in_protected_class: bool,
    ignore_default_companion_object: bool,
}

impl UndocumentedPublicClass {
    /// `visitObjectDeclaration` returns without visiting the object's members.
    fn skips_object(&self, t: &SyntaxTree, object: NodeId) -> bool {
        let non_public_default_companion =
            is_default_companion_object(t, object) && (!is_public(t, object) || self.ignore_default_companion_object);
        non_public_default_companion || is_declaration_local(t, object) || !self.search_in_inner_object
    }

    fn requires_documentation(&self, t: &SyntaxTree, class: NodeId) -> bool {
        let top_level = t.is_top_level(class);
        let interface = t.is_interface(class);
        let inner = t.is_inner(class);
        top_level
            || (!interface && inner && self.search_in_inner_class)
            || (!interface && !top_level && !inner && self.search_in_nested_class)
            || (!top_level && interface && self.search_in_inner_interface)
    }

    fn report_if_undocumented(&self, ctx: &mut FileContext<'_>, element: NodeId) {
        let t = ctx.tree;
        let protected = self.search_in_protected_class;
        if is_public_inherited(t, element, protected) && is_public_not_overridden(t, element, protected) && doc_comment(t, element).is_none()
        {
            let message = format!("{} is missing required documentation.", name_as_safe_name(t, element));
            report_at_name(ctx, element, message);
        }
    }
}

/// `isCompanion() && nameAsSafeName == "Companion" && nameIdentifier?.text != "Companion"`.
fn is_default_companion_object(t: &SyntaxTree, object: NodeId) -> bool {
    t.is_companion(object) && name_as_safe_name(t, object) == "Companion" && t.name_text(object) != Some("Companion")
}

impl Rule for UndocumentedPublicClass {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        let visited = |id: NodeId| !t.ancestors(id).any(|a| t.kind(a) == OBJECT_DECLARATION && self.skips_object(t, a));
        // Enum entries are KtClasses too, but `notEnumEntry()` never reports them.
        for &class in ctx.nodes(CLASS) {
            if self.requires_documentation(t, class) && visited(class) {
                self.report_if_undocumented(ctx, class);
            }
        }
        for &object in ctx.nodes(OBJECT_DECLARATION) {
            if !self.skips_object(t, object) && visited(object) {
                self.report_if_undocumented(ctx, object);
            }
        }
    }
}

// Port of detekt-rules-comments/src/test/kotlin/dev/detekt/rules/comments/UndocumentedPublicClassSpec.kt
#[cfg(test)]
mod tests {
    use crate::count_case;

    const INNER: &str = "/** Some doc */\nclass TestInner {\n    inner class Inner\n}";
    const INNER_OBJECT: &str = "/** Some doc */\nclass TestInner {\n    object Inner\n}";
    const INNER_INTERFACE: &str = "/** Some doc */\nclass TestInner {\n    interface Something\n}";
    const NESTED: &str = "/** Some doc */\nclass TestNested {\n    class Nested\n}";
    const NESTED_PUBLIC: &str = "/** Some doc */\nclass TestNested {\n    public class Nested\n}";
    const NESTED_PRIVATE: &str = "/** Some doc */\nclass TestNested {\n    private class Nested\n}";

    count_case!(should_report_inner_classes_by_default, "", INNER, 1);
    count_case!(should_report_inner_object_by_default, "", INNER_OBJECT, 1);
    count_case!(should_report_inner_interfaces_by_default, "", INNER_INTERFACE, 1);
    count_case!(should_report_nested_classes_by_default, "", NESTED, 1);
    count_case!(should_report_explicit_public_nested_classes_by_default, "", NESTED_PUBLIC, 1);
    count_case!(should_not_report_internal_classes, "", "internal class TestNested {}", 0);
    count_case!(should_not_report_private_classes, "", "private class TestNested {}", 0);
    count_case!(should_not_report_nested_private_classes, "", NESTED_PRIVATE, 0);
    count_case!(should_not_report_inner_classes_when_turned_off, "searchInInnerClass: false", INNER, 0);
    count_case!(should_not_report_inner_objects_when_turned_off, "searchInInnerObject: false", INNER_OBJECT, 0);
    count_case!(should_not_report_inner_interfaces_when_turned_off, "searchInInnerInterface: false", INNER_INTERFACE, 0);
    count_case!(should_not_report_nested_classes_when_turned_off, "searchInNestedClass: false", NESTED, 0);
    count_case!(should_report_missing_doc_over_object_declaration, "", "object o", 1);
    count_case!(should_not_report_non_public_nested_classes, "", r#"
        internal class Outer {
            class Nested
            inner class Inner
        }
    "#, 0);
    count_case!(should_not_report_non_public_nested_interfaces, "", r#"
        internal class Outer {
            interface Inner
        }
    "#, 0);
    count_case!(should_not_report_non_public_nested_objects, "", r#"
        internal class Outer {
            object Inner
        }
    "#, 0);
    count_case!(should_not_report_for_documented_public_object, "", r#"
        /**
         * Class docs not being recognized.
         */
        object Main {
            /**
             * The entry point for the application.
             *
             * @param args The list of process arguments.
             */
            @JvmStatic
            fun main(args: Array<String>) {
            }
        }
    "#, 0);
    count_case!(should_not_report_for_anonymous_objects, "", r#"
        fun main(args: Array<String>) {
            val value = object : Iterator<Int> {
                override fun hasNext() = true
                override fun next() = 1
            }
        }
    "#, 0);
    count_case!(should_not_report_for_fun_interfaces, "", r#"
        /**
         * This interface is an example
         */
        fun interface Example {
            /**
             * Trigger when done
             */
            fun onComplete()
        }
    "#, 0);
    count_case!(should_report_for_uncommented_interface, "", r#"
        fun interface Interface {
            /**
            * This method has a comment but
            * the parent interface does not
            */
            fun abstractMethod()
        }
    "#, 1);
    const PROTECTED: &str = r#"
        /**
         * Sample KDoc for parent class.
         */
        class Test {
            protected class ProtectedClass
        }
    "#;
    count_case!(does_not_report_protected_class_by_default, "", PROTECTED, 0);
    count_case!(reports_protected_class_if_configured, "searchInProtectedClass: true", PROTECTED, 1);
    count_case!(should_report_in_public_companion_class_7217, "", r#"
        public object PublicObject
        public class PublicClass {
            public companion object
        }
    "#, 3);
    count_case!(should_not_report_in_public_default_companion_class_with_content_if_ignored, "ignoreDefaultCompanionObject: true", r#"
        /** Some doc */
        public class PublicWithContent {
            public companion object {
                public val x: String = ""
            }
        }
        /** Some doc */
        public class DefaultPublicWithContent {
            companion object {
                public val x: String = ""
            }
        }
        /** Some doc */
        public class PublicEmpty {
            public companion object
        }
        /** Some doc */
        public class DefaultPublicEmpty {
            companion object
        }
    "#, 0);
    count_case!(should_report_in_public_default_companion_object_named_companion_if_ignored, "ignoreDefaultCompanionObject: true", r#"
        /** Some doc */
        public class ContentClass {
            public companion object Companion {
                public val x: String = ""
            }
        }
        /** Some doc */
        public class EmptyPublic {
            public companion object Companion
        }
        /** Some doc */
        public class EmptyDefaultPublic {
            companion object Companion
        }
        /** Some doc */
        public class ContentDefaultPublic {
            companion object Companion{
                public val x: String = ""
            }
        }
    "#, 4);
    count_case!(should_report_for_public_named_companion_classes_if_ignore_disabled, "ignoreDefaultCompanionObject: true", r#"
        /** Some doc */
        public class ContentClass {
            public companion object Content {
                public val x: String = ""
            }
        }
        /** Some doc */
        public class BracesClass {
            public companion object Braces {}
        }
        /** Some doc */
        public class EmptyClass {
            public companion object Empty
        }
    "#, 3);
    count_case!(should_not_report_in_private_or_internal_companion_class_7217, "", r#"
        public class PublicObject {
            internal companion object
        }
        public class PublicClass {
            private companion object
        }
    "#, 2);
    count_case!(enum_classes_does_not_report_documented_enum_class_in_public_enum, "", r#"
        /**
        * This is PublicEnum
        */
        enum class PublicEnum {
            Foo,
            Bar,
        }
    "#, 0);
    count_case!(enum_classes_does_report_undocumented_enum_class_in_public_enum, "", r#"
        enum class PublicEnum {
            Foo,
            Bar,
        }
    "#, 1);
    count_case!(enum_classes_does_not_report_undocumented_enum_entries_in_private_and_internal_enum, "", r#"
        private enum class PrivateEnum {
            Foo,
            Bar,
        }
        internal enum class InternalEnum {
            Foo,
            Bar,
        }
    "#, 0);
}
