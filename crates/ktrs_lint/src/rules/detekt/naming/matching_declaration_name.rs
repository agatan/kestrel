//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/MatchingDeclarationName.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use std::path::Path;

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util::name_range;
use crate::config::Config;
use crate::psi::{is_declaration, Psi};
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const COMMON_KOTLIN_KMP_PLATFORM_TARGET_SUFFIXES: &[&str] =
    &["ios", "android", "js", "jvm", "native", "iosArm64", "iosX64", "macosX64", "mingwX64", "linuxX64"];

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "MatchingDeclarationName",
            rule_set: "naming",
            description: "If a source file contains only a single non-private top-level class or object, the file name should reflect the case-sensitive name plus the .kt extension.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(MatchingDeclarationName {
                meta: meta.clone(),
                must_be_first: config.bool_or("mustBeFirst", true),
                multiplatform_targets: config.str_list_or("multiplatformTargets", COMMON_KOTLIN_KMP_PLATFORM_TARGET_SUFFIXES),
            })
        },
    }
}

struct MatchingDeclarationName {
    meta: RuleMeta,
    must_be_first: bool,
    multiplatform_targets: Vec<String>,
}

/// `KtFile.declarations`: top-level declarations, or the script's declarations for `.kts` files.
fn file_declarations(t: &SyntaxTree) -> Vec<NodeId> {
    let container = match t.first_child_of_kind(NodeId::ROOT, SCRIPT) {
        Some(script) => match t.first_child_of_kind(script, BLOCK) {
            Some(block) => block,
            None => return Vec::new(),
        },
        None => NodeId::ROOT,
    };
    t.children(container).filter(|c| is_declaration(t.kind(*c))).collect()
}

/// `PsiFile.fileNameWithoutSuffix`: strips `.<platform>.kt`, `.kt` or `.kts` (first match wins).
fn file_name_without_suffix<'a>(file_name: &'a str, multiplatform_targets: &[String]) -> &'a str {
    let platform_suffix = multiplatform_targets.iter().find_map(|p| {
        let stem = file_name.strip_suffix(".kt")?.strip_suffix(p.as_str())?;
        stem.strip_suffix('.')
    });
    platform_suffix.or_else(|| file_name.strip_suffix(".kt")).or_else(|| file_name.strip_suffix(".kts")).unwrap_or(file_name)
}

impl Rule for MatchingDeclarationName {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        let all = file_declarations(t);
        let mut classes = all.iter().copied().filter(|d| matches!(t.kind(*d), CLASS | OBJECT_DECLARATION) && !t.is_private(*d));
        let (Some(declaration), None) = (classes.next(), classes.next()) else { return };
        if self.must_be_first && all.first() != Some(&declaration) {
            return;
        }
        let file_name = Path::new(ctx.path).file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
        let filename = file_name_without_suffix(&file_name, &self.multiplatform_targets);
        let declaration_name = t.name(declaration);
        let has_no_matching_type_alias = all.iter().filter(|d| t.kind(**d) == TYPEALIAS).all(|a| t.name(*a) != Some(filename));
        if declaration_name != Some(filename) && has_no_matching_type_alias {
            let (start, end) = name_range(t, declaration);
            // detekt attaches the finding to the file, so only `@file:Suppress` suppresses it.
            ctx.report_range(
                NodeId::ROOT,
                start,
                end,
                format!(
                    "The file name '{filename}' does not match the name of the single top-level declaration '{}'.",
                    declaration_name.unwrap_or("null")
                ),
            );
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/MatchingDeclarationNameSpec.kt
#[cfg(test)]
mod tests {
    use super::file_name_without_suffix;
    use crate::rules::detekt::test_util::{lint_file, starts, trim_indent};

    fn lint(code: &str, filename: &str) -> Vec<crate::engine::Issue> {
        lint_file(super::provider(), "", filename, code)
    }

    #[test]
    fn should_pass_for_object_declaration() {
        assert!(lint("object O", "O.kt").is_empty());
    }

    #[test]
    fn should_pass_for_suppress() {
        let code = trim_indent(
            r#"
            @file:Suppress("MatchingDeclarationName")

            object O
            "#,
        );
        assert!(lint(&code, "Objects.kt").is_empty());
    }

    #[test]
    fn should_pass_for_class_declaration() {
        assert!(lint("class C", "C.kt").is_empty());
    }

    #[test]
    fn should_pass_for_interface_declaration() {
        assert!(lint("interface I", "I.kt").is_empty());
    }

    #[test]
    fn should_pass_for_enum_declaration() {
        let code = trim_indent(
            r#"
            enum class E {
                ONE, TWO, THREE
            }
            "#,
        );
        assert!(lint(&code, "E.kt").is_empty());
    }

    #[test]
    fn should_pass_for_multiple_declaration() {
        let code = trim_indent(
            r#"
            class C
            object O
            fun a() = 5
            "#,
        );
        assert!(lint(&code, "MultiDeclarations.kt").is_empty());
    }

    #[test]
    fn should_pass_for_class_declaration_with_utility_functions() {
        let code = trim_indent(
            r#"
            class C
            fun a() = 5
            fun C.b() = 5
            "#,
        );
        assert!(lint(&code, "C.kt").is_empty());
    }

    #[test]
    fn should_pass_for_class_declaration_not_as_first_declaration_with_utility_functions() {
        let code = trim_indent(
            r#"
            fun a() = 5
            fun C.b() = 5
            class C
            "#,
        );
        assert!(lint(&code, "Classes.kt").is_empty());
    }

    #[test]
    fn should_pass_for_private_class_declaration() {
        let code = trim_indent(
            r#"
            private class C
            fun a() = 5
            "#,
        );
        assert!(lint(&code, "b.kt").is_empty());
    }

    #[test]
    fn should_pass_for_a_class_with_a_typealias() {
        let code = trim_indent(
            r#"
            typealias Foo = FooImpl

            class FooImpl {}
            "#,
        );
        assert!(lint(&code, "Foo.kt").is_empty());
    }

    #[test]
    fn should_pass_for_class_declaration_and_name_with_platform_suffix() {
        assert!(lint("actual class C", "C.android.kt").is_empty());
    }

    #[test]
    fn should_pass_for_class_declaration_and_name_with_custom_platform_suffix() {
        assert!(lint_file(super::provider(), "multiplatformTargets: ['mySuffix']", "C.mySuffix.kt", "actual class C").is_empty());
    }

    #[test]
    fn should_not_pass_for_object_declaration() {
        assert_eq!(starts(&lint("object O", "Objects.kt")), [(1, 8)]);
    }

    #[test]
    fn should_not_pass_for_class_declaration_with_name_and_unknown_suffix() {
        assert_eq!(starts(&lint("class C", "Object.mySuffix.kt")), [(1, 7)]);
    }

    #[test]
    fn should_not_pass_for_object_declaration_even_with_suppress_on_the_object() {
        assert_eq!(starts(&lint(r#"@Suppress("MatchingDeclarationName") object O"#, "Objects.kt")), [(1, 45)]);
    }

    #[test]
    fn should_not_pass_for_class_declaration() {
        let findings = lint("class C", "Classes.kt");
        assert_eq!(starts(&findings), [(1, 7)]);
        assert_eq!(
            findings[0].finding.message,
            "The file name 'Classes' does not match the name of the single top-level declaration 'C'."
        );
    }

    #[test]
    fn should_not_pass_for_class_declaration_as_first_declaration_with_utility_functions() {
        let code = trim_indent(
            r#"
            class C
            fun a() = 5
            fun C.b() = 5
            "#,
        );
        assert_eq!(starts(&lint(&code, "ClassUtils.kt")), [(1, 7)]);
    }

    #[test]
    fn should_not_pass_for_interface_declaration() {
        assert_eq!(starts(&lint("interface I", "Not_I.kt")), [(1, 11)]);
    }

    #[test]
    fn should_not_pass_for_enum_declaration() {
        let code = trim_indent(
            r#"
            enum class NOT_E {
                ONE, TWO, THREE
            }
            "#,
        );
        assert_eq!(starts(&lint(&code, "E.kt")), [(1, 12)]);
    }

    #[test]
    fn should_not_pass_for_a_typealias_with_a_different_name() {
        let code = trim_indent(
            r#"
            class FooImpl {}
            typealias Bar = FooImpl
            "#,
        );
        assert_eq!(lint(&code, "Foo.kt").len(), 1);
    }

    #[test]
    fn should_not_pass_for_class_declaration_not_as_first_declaration_with_utility_functions_when_must_be_first_is_false() {
        let code = trim_indent(
            r#"
            fun a() = 5
            fun C.b() = 5
            class C
            "#,
        );
        assert_eq!(starts(&lint_file(super::provider(), "mustBeFirst: false", "Classes.kt", &code)), [(3, 7)]);
    }

    #[test]
    fn should_not_pass_for_class_declaration_and_name_with_common_suffix() {
        assert_eq!(starts(&lint("class C", "C.common.kt")), [(1, 7)]);
    }

    #[test]
    fn should_pass_for_class_declaration_and_name_with_platform_suffix_if_passed_empty_platform_suffixes() {
        assert_eq!(starts(&lint_file(super::provider(), "multiplatformTargets: []", "C.jvm.kt", "actual class C")), [(1, 14)]);
    }

    #[test]
    fn should_remove_kt_suffix() {
        assert_eq!(file_name_without_suffix("C.kt", &[]), "C");
    }

    #[test]
    fn should_remove_kts_suffix() {
        assert_eq!(file_name_without_suffix("C.kts", &[]), "C");
    }

    #[test]
    fn should_not_remove_non_kotlin_suffixes() {
        assert_eq!(file_name_without_suffix("C.java", &[]), "C.java");
    }

    #[test]
    fn should_not_remove_common_suffix() {
        assert_eq!(file_name_without_suffix("C.common", &[]), "C.common");
    }

    #[test]
    fn should_not_remove_common_ktx_suffix() {
        assert_eq!(file_name_without_suffix("C.common.ktx", &[]), "C.common.ktx");
    }
}
