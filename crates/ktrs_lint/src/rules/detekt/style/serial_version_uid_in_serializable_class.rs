//! Port of detekt-rules-style/src/main/kotlin/dev/detekt/rules/style/SerialVersionUIDInSerializableClass.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::util_part2::psi_children;
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const WRONG_SIGNATURE: &str = "The property `serialVersionUID` signature is not correct. `serialVersionUID` should be `private` and `constant` and its type should be `Long`";

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "SerialVersionUIDInSerializableClass",
            rule_set: "style",
            description: "A class which implements the Serializable interface does not define a correct serialVersionUID field. The serialVersionUID field should be a private constant long value inside a companion object.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, _config: &Config| Box::new(SerialVersionUIDInSerializableClass { meta: meta.clone() }),
    }
}

struct SerialVersionUIDInSerializableClass {
    meta: RuleMeta,
}

impl Rule for SerialVersionUIDInSerializableClass {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // `visitClass` is also called for enum entries (`KtEnumEntry` is a `KtClass`).
        for kind in [CLASS, ENUM_ENTRY] {
            for &class in ctx.nodes(kind) {
                if t.is_interface(class) || !is_implementing_serializable(t, class) {
                    continue;
                }
                let finding = match t.companion_objects(class).first() {
                    None => Some((class, issue_message(t, class, "class"))),
                    Some(&companion) => search_serial_version_uid_finding(t, companion, class),
                };
                if let Some((element, message)) = finding {
                    report_at_name(ctx, element, message);
                }
            }
        }
        for &object in ctx.nodes(OBJECT_DECLARATION) {
            if !t.is_companion(object) && is_implementing_serializable(t, object) {
                if let Some((element, message)) = search_serial_version_uid_finding(t, object, object) {
                    report_at_name(ctx, element, message);
                }
            }
        }
    }
}

fn report_at_name(ctx: &mut FileContext<'_>, element: NodeId, message: String) {
    let n = *ctx.tree.node(ctx.tree.name_or_self(element));
    ctx.report_range(element, n.start, n.end, message);
}

fn is_implementing_serializable(t: &SyntaxTree, class_or_object: NodeId) -> bool {
    t.super_type_list_entries(class_or_object).iter().any(|e| t.node_text(*e) == "Serializable")
}

fn issue_message(t: &SyntaxTree, declaration: NodeId, type_of_declaration: &str) -> String {
    let name = t.name(declaration).unwrap_or("<no name provided>");
    format!("The {type_of_declaration} {name} implements the `Serializable` interface and should thus define a `serialVersionUID`.")
}

fn search_serial_version_uid_finding(t: &SyntaxTree, object: NodeId, parent_declaration: NodeId) -> Option<(NodeId, String)> {
    let property = t
        .class_body(object)
        .and_then(|b| t.children_of_kind(b, PROPERTY).find(|p| t.name(*p) == Some("serialVersionUID")));
    let Some(property) = property else {
        let type_of_declaration = if t.kind(parent_declaration) == CLASS { "class" } else { "object" };
        return Some((parent_declaration, issue_message(t, parent_declaration, type_of_declaration)));
    };
    let is_property_private = t.is_private(object) || t.is_private(property);
    if t.has_modifier(property, CONST_KEYWORD) && is_long_property(t, property) && is_property_private {
        None
    } else {
        Some((property, WRONG_SIGNATURE.to_owned()))
    }
}

fn is_long_property(t: &SyntaxTree, property: NodeId) -> bool {
    t.type_reference(property).is_some_and(|tr| t.node_text(tr) == "Long") || has_long_assignment(t, property)
}

fn has_long_assignment(t: &SyntaxTree, property: NodeId) -> bool {
    let mut candidates = psi_children(t, property).filter(|c| {
        matches!(t.kind(*c), INTEGER_CONSTANT | FLOAT_CONSTANT | BOOLEAN_CONSTANT | CHARACTER_CONSTANT | NULL | PREFIX_EXPRESSION)
    });
    let (Some(single), None) = (candidates.next(), candidates.next()) else { return false };
    let text = t.node_text(single);
    text.strip_suffix('L').is_some_and(|digits| digits.parse::<i64>().is_ok())
}

// Port of detekt-rules-style/src/test/kotlin/dev/detekt/rules/style/SerialVersionUIDInSerializableClassSpec.kt
#[cfg(test)]
mod tests {
    use crate::engine::Issue;
    use crate::rules::detekt::test_util::{lint, trim_indent};

    const WRONG: &str = super::WRONG_SIGNATURE;

    fn lint_code(code: &str) -> Vec<Issue> {
        lint(super::provider(), &trim_indent(code))
    }

    /// (message, start line/col, end line/col)
    fn summary(code: &str) -> Vec<(String, (u32, u32), (u32, u32))> {
        let issues = lint(super::provider(), &trim_indent(code));
        issues
            .iter()
            .map(|i| (i.finding.message.clone(), (i.line, i.column), (i.end_line, i.end_column)))
            .collect()
    }

    #[test]
    fn reports_class_with_no_serial_version_uid() {
        let code = r#"
            import java.io.Serializable

            class C : Serializable
        "#;
        assert_eq!(
            summary(code),
            vec![("The class C implements the `Serializable` interface and should thus define a `serialVersionUID`.".to_owned(), (3, 7), (3, 8))]
        );
    }

    #[test]
    fn reports_class_with_wrong_datatype() {
        let code = r#"
            import java.io.Serializable

            class C : Serializable {
                companion object {
                    private const val serialVersionUID = 1
                }
            }
        "#;
        assert_eq!(summary(code), vec![(WRONG.to_owned(), (5, 27), (5, 43))]);
    }

    #[test]
    fn reports_class_with_wrong_explicitly_defined_datatype() {
        let code = r#"
            import java.io.Serializable

            class C : Serializable {
                companion object {
                    private const val serialVersionUID: Int = 1
                }
            }
        "#;
        assert_eq!(summary(code), vec![(WRONG.to_owned(), (5, 27), (5, 43))]);
    }

    #[test]
    fn reports_class_with_wrong_visibility() {
        let code = r#"
            import java.io.Serializable

            class C : Serializable {
                companion object {
                    const val serialVersionUID: Long = 1L
                }
            }
        "#;
        assert_eq!(summary(code), vec![(WRONG.to_owned(), (5, 19), (5, 35))]);
    }

    #[test]
    fn reports_class_with_wrong_naming_and_without_const_modifier() {
        let code = r#"
            import java.io.Serializable

            class C : Serializable {
                companion object {
                    private const val serialVersionUUID = 1L
                }

                object NestedIncorrectSerialVersionUID : Serializable {
                    private val serialVersionUUID = 1L
                }
            }
        "#;
        assert_eq!(
            summary(code),
            vec![
                ("The class C implements the `Serializable` interface and should thus define a `serialVersionUID`.".to_owned(), (3, 7), (3, 8)),
                (
                    "The object NestedIncorrectSerialVersionUID implements the `Serializable` interface and should thus define a `serialVersionUID`."
                        .to_owned(),
                    (8, 12),
                    (8, 43)
                ),
            ]
        );
    }

    #[test]
    fn reports_nested_object_without_const_modifier() {
        let code = r#"
            import java.io.Serializable

            object A : Serializable {
                object B : Serializable {
                    private val serialVersionUID = 1L
                }

                private val serialVersionUID = 1L
            }
        "#;
        assert_eq!(summary(code), vec![(WRONG.to_owned(), (5, 21), (5, 37)), (WRONG.to_owned(), (8, 17), (8, 33))]);
    }

    #[test]
    fn reports_nested_class_without_const_modifier() {
        let code = r#"
            import java.io.Serializable

            class A : Serializable {
                class B : Serializable {
                    companion object {
                        private val serialVersionUID = 1L
                    }
                }

                companion object {
                    private val serialVersionUID = 1L
                }
            }
        "#;
        assert_eq!(summary(code), vec![(WRONG.to_owned(), (6, 25), (6, 41)), (WRONG.to_owned(), (11, 21), (11, 37))]);
    }

    #[test]
    fn reports_nested_class_without_serial_version_uid_property() {
        let code = r#"
            import java.io.Serializable

            class A : Serializable {
                class B : Serializable
            }
        "#;
        assert_eq!(
            summary(code),
            vec![
                ("The class A implements the `Serializable` interface and should thus define a `serialVersionUID`.".to_owned(), (3, 7), (3, 8)),
                ("The class B implements the `Serializable` interface and should thus define a `serialVersionUID`.".to_owned(), (4, 11), (4, 12)),
            ]
        );
    }

    #[test]
    fn does_not_report_a_unserializable_class() {
        assert!(lint_code("class NoSerializableClass").is_empty());
    }

    #[test]
    fn does_not_report_an_interface_that_implements_serializable() {
        let code = r#"
            import java.io.Serializable

            interface I : Serializable
        "#;
        assert!(lint_code(code).is_empty());
    }

    #[test]
    fn does_not_report_uid_constant_with_positive_value() {
        let code = r#"
            import java.io.Serializable

            class C : Serializable {
                companion object {
                    private const val serialVersionUID = 1L
                }
            }
        "#;
        assert!(lint_code(code).is_empty());
    }

    #[test]
    fn does_not_report_uid_constant_with_negative_value() {
        let code = r#"
            import java.io.Serializable

            class C : Serializable {
                companion object {
                    private const val serialVersionUID = -1L
                }
            }
        "#;
        assert!(lint_code(code).is_empty());
    }

    #[test]
    fn does_not_report_uid_constant_with_explicit_long_type() {
        let code = r#"
            import java.io.Serializable

            class C : Serializable {
                companion object {
                    private const val serialVersionUID: Long = 1
                }
            }
        "#;
        assert!(lint_code(code).is_empty());
    }

    #[test]
    fn does_not_report_constant_in_private_companion_object() {
        let code = r#"
            import java.io.Serializable

            class C : Serializable {
                private companion object {
                    const val serialVersionUID: Long = 1
                }
            }
        "#;
        assert!(lint_code(code).is_empty());
    }
}
