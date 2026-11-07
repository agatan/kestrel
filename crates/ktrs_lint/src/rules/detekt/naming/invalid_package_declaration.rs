//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/InvalidPackageDeclaration.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use std::path::{Component, Path};

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;

use super::util::package_qualified_name;
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "InvalidPackageDeclaration",
            rule_set: "naming",
            description: "Kotlin source files should be stored in the directory corresponding to its package statement.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(InvalidPackageDeclaration {
                meta: meta.clone(),
                root_package: fq_name_segments(&config.str_or("rootPackage", "")),
                require_root_in_declaration: config.bool_or("requireRootInDeclaration", false),
            })
        },
    }
}

struct InvalidPackageDeclaration {
    meta: RuleMeta,
    /// `FqName(rootPackage).pathSegments()`.
    root_package: Vec<String>,
    require_root_in_declaration: bool,
}

/// `FqName(name).pathSegments()` (the root package has no segments).
fn fq_name_segments(name: &str) -> Vec<String> {
    if name.is_empty() {
        Vec::new()
    } else {
        name.split('.').map(str::to_owned).collect()
    }
}

impl Rule for InvalidPackageDeclaration {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        let Some(directive) = t.first_child_of_kind(NodeId::ROOT, PACKAGE_DIRECTIVE) else { return };
        let qualified_name = package_qualified_name(t, directive);
        if qualified_name.is_empty() {
            return;
        }
        let package_name: Vec<&str> = qualified_name.split('.').collect();
        // `FqName.startsWith`: segment-wise prefix.
        let starts_with_root = package_name.len() >= self.root_package.len()
            && package_name.iter().zip(&self.root_package).all(|(a, b)| *a == b.as_str());
        if self.require_root_in_declaration && !starts_with_root {
            ctx.report(directive, "The package declaration is missing the root package");
            return;
        }

        // detekt joins the name elements of `Path(file).parent` (no root, no prefix) with `|` and
        // checks that the result ends with `|` + the expected package segments.
        let drop_count = if starts_with_root { self.root_package.len() } else { 0 };
        let expected_path = package_name[drop_count..].join("|");
        if expected_path.is_empty() {
            return;
        }
        let parent = Path::new(ctx.path).parent().unwrap_or(Path::new(""));
        let normalized_file_path = parent
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("|");
        if !normalized_file_path.ends_with(&format!("|{expected_path}")) {
            ctx.report(directive, "The package declaration does not match the actual file location.");
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/InvalidPackageDeclarationSpec.kt
// (the resource files of the spec are inlined).
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_file, text_locations};

    const BASE: &str = "src/test/resources/InvalidPackageDeclarationSpec/src";
    const ROOT: &str = "rootPackage: 'com.example'";
    const ROOT_REQUIRED: &str = "rootPackage: 'com.example'\nrequireRootInDeclaration: true";

    fn lint(config: &str, path: &str, package: &str) -> Vec<crate::engine::Issue> {
        lint_file(super::provider(), config, &format!("{BASE}/{path}"), &format!("package {package}\n\nclass C\n"))
    }

    #[test]
    fn should_pass_if_package_declaration_is_correct() {
        assert!(lint("", "foo/bar/correct.kt", "foo.bar").is_empty());
    }

    #[test]
    fn should_report_if_package_declaration_does_not_match_source_location() {
        let findings = lint("", "bar/incorrect.kt", "foo");
        assert_eq!(text_locations(&findings), [(0, 11)]);
        assert_eq!(findings[0].finding.message, "The package declaration does not match the actual file location.");
    }

    #[test]
    fn with_root_package_should_pass_if_file_is_located_within_the_root_package() {
        assert!(lint(ROOT, "File.kt", "com.example").is_empty());
    }

    #[test]
    fn with_root_package_should_pass_if_file_is_located_relative_to_root_package() {
        assert!(lint(ROOT, "foo/bar/File.kt", "com.example.foo.bar").is_empty());
    }

    #[test]
    fn with_root_package_should_pass_if_file_is_located_in_directory_corresponding_to_package_declaration() {
        assert!(lint(ROOT, "com/example/foo/bar/File.kt", "com.example.foo.bar").is_empty());
    }

    #[test]
    fn with_root_package_should_report_if_package_declaration_does_not_match() {
        assert_eq!(lint(ROOT, "foo/bar/MismatchedDeclaration.kt", "com.example.foo.baz").len(), 1);
    }

    #[test]
    fn with_root_package_should_report_if_file_path_matches_root_package_but_package_declaration_differs() {
        assert_eq!(lint(ROOT, "com/example/File.kt", "io.foo.bar").len(), 1);
    }

    #[test]
    fn with_root_package_required_should_pass_if_declaration_starts_with_root_package() {
        assert!(lint(ROOT_REQUIRED, "foo/bar/File.kt", "com.example.foo.bar").is_empty());
        assert!(lint(ROOT_REQUIRED, "com/example/foo/bar/File.kt", "com.example.foo.bar").is_empty());
    }

    #[test]
    fn with_root_package_required_should_report_if_root_package_is_missing() {
        let findings = lint(ROOT_REQUIRED, "foo/bar/rootPackageMissing.kt", "foo.bar");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].finding.message, "The package declaration is missing the root package");
    }

    #[test]
    fn with_root_package_required_should_report_if_declaration_only_shares_a_prefix_with_root_package() {
        assert_eq!(lint(ROOT_REQUIRED, "com/example_extra/File.kt", "com.example_extra").len(), 1);
    }

    #[test]
    fn ignores_files_without_package() {
        assert!(lint_file(super::provider(), "", "src/foo/File.kt", "class C").is_empty());
    }
}
