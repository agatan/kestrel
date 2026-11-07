//! Port of detekt-rules-comments/src/main/kotlin/dev/detekt/rules/comments/OutdatedDocumentation.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use super::kdoc::{doc_comment, kt_is_whitespace, KDoc, KnownTag, Tag};
use super::util::{name_as_safe_name, report_at_name};
use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "OutdatedDocumentation",
            rule_set: "comments",
            description: "KDoc comments should match the actual function or class signature",
            active_by_default: false,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(OutdatedDocumentation {
                meta: meta.clone(),
                match_type_parameters: config.bool_or("matchTypeParameters", true),
                match_declarations_order: config.bool_or("matchDeclarationsOrder", true),
                allow_param_on_constructor_properties: config.bool_or("allowParamOnConstructorProperties", false),
                exhaustive: config.bool_or("exhaustive", true),
            })
        },
    }
}

struct OutdatedDocumentation {
    meta: RuleMeta,
    match_type_parameters: bool,
    match_declarations_order: bool,
    allow_param_on_constructor_properties: bool,
    exhaustive: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DeclarationType {
    Param,
    Property,
    Any,
}

#[derive(Clone, Debug)]
struct Declaration<'a> {
    name: &'a str,
    ty: DeclarationType,
}

impl Rule for OutdatedDocumentation {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let t = ctx.tree;
        // `visitClass` (also called for enum entries, which are `KtClass`es).
        for kind in [CLASS, ENUM_ENTRY] {
            for &class in ctx.nodes(kind) {
                let Some(doc) = doc_declarations(t, class) else { continue };
                let class_declarations = self.class_declarations(t, class);
                let Some(reason) = self.find_mismatch_reason(&doc, &class_declarations) else { continue };
                let report = !is_internal_or_private(t, t.primary_constructor(class)) || {
                    let without_params: Vec<_> = class_declarations.into_iter().filter(|d| d.ty != DeclarationType::Param).collect();
                    self.find_mismatch_reason(&doc, &without_params).is_some()
                };
                if report {
                    report_finding(ctx, class, &reason);
                }
            }
        }
        for &constructor in ctx.nodes(SECONDARY_CONSTRUCTOR) {
            let Some(doc) = doc_declarations(t, constructor) else { continue };
            let declarations = self.value_parameter_declarations(t, &t.value_parameters(constructor));
            if let Some(reason) = self.find_mismatch_reason(&doc, &declarations) {
                report_finding(ctx, constructor, &reason);
            }
        }
        for &function in ctx.nodes(FUN) {
            let Some(doc) = doc_declarations(t, function) else { continue };
            let mut declarations = self.type_parameter_declarations(t, function);
            declarations.extend(t.value_parameters(function).into_iter().filter_map(|p| t.name(p)).map(param));
            if let Some(reason) = self.find_mismatch_reason(&doc, &declarations) {
                report_finding(ctx, function, &reason);
            }
        }
    }
}

fn param(name: &str) -> Declaration<'_> {
    Declaration { name, ty: DeclarationType::Param }
}

fn report_finding(ctx: &mut FileContext<'_>, element: NodeId, reason: &str) {
    let message = format!("Documentation of {} is outdated: {reason}", name_as_safe_name(ctx.tree, element));
    report_at_name(ctx, element, message);
}

fn is_internal_or_private(t: &SyntaxTree, primary_constructor: Option<NodeId>) -> bool {
    primary_constructor.is_some_and(|c| t.is_internal(c) || t.is_private(c))
}

/// The `@param` / `@property` declarations of `element`'s KDoc; `None` without KDoc or when
/// it documents no parameters (`findDocumentationMismatch` returns early).
fn doc_declarations(t: &SyntaxTree, element: NodeId) -> Option<Vec<Declaration<'_>>> {
    let doc = doc_comment(t, element)?;
    let text = t.node_text(doc);
    // Every declaration comes from a `@param` / `@property` tag or line.
    if !text.contains("@param") && !text.contains("@property") && !text.to_ascii_lowercase().contains("@p") {
        return None;
    }
    let kdoc = KDoc::of(t, doc);
    let mut declarations = Vec::new();
    for section in kdoc.sections() {
        for tag in section.tags() {
            process_doc_tag(&tag, &mut declarations);
        }
    }
    (!declarations.is_empty()).then_some(declarations)
}

fn process_doc_tag<'a>(tag: &Tag<'_, 'a>, out: &mut Vec<Declaration<'a>>) {
    if let Some(subject) = tag.subject_name() {
        match tag.known_tag() {
            Some(KnownTag::Param) => out.push(Declaration { name: subject, ty: DeclarationType::Param }),
            Some(KnownTag::Property) => out.push(Declaration { name: subject, ty: DeclarationType::Property }),
            _ => {}
        }
    }
    find_swallowed_declarations(tag.text(), out);
}

/// The KDoc lexer treats a tag description consisting only of an inline code span (e.g.
/// ``@param x `[0, 1]` ``) as a code span that continues on the following lines, so subsequent
/// tags are merged into the current tag as raw text. Recover them from the tag text.
fn find_swallowed_declarations<'a>(text: &'a str, out: &mut Vec<Declaration<'a>>) {
    let mut in_fenced_code_block = false;
    for line in kt_line_sequence(text).skip(1) {
        let line = line.trim_start_matches(kt_is_whitespace);
        let line = line.strip_prefix('*').unwrap_or(line).trim_matches(kt_is_whitespace);
        if line.starts_with("```") {
            in_fenced_code_block = !in_fenced_code_block;
            continue;
        }
        if in_fenced_code_block {
            continue;
        }
        if let Some(d) = swallowed_tag(line) {
            out.push(d);
        }
    }
}

/// `Regex("""^@(param|property)\s+\[?([^\s\[\]]+)]?""").find(line)`.
fn swallowed_tag(line: &str) -> Option<Declaration<'_>> {
    let is_java_space = |c: char| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r');
    let (rest, ty) = if let Some(r) = line.strip_prefix("@param") {
        (r, DeclarationType::Param)
    } else if let Some(r) = line.strip_prefix("@property") {
        (r, DeclarationType::Property)
    } else {
        return None;
    };
    let after_space = rest.trim_start_matches(is_java_space);
    if after_space.len() == rest.len() {
        return None;
    }
    // `\[?` is greedy but may backtrack: `[` is excluded from the name, so an optional
    // leading bracket is simply skipped.
    let name_start = after_space.strip_prefix('[').unwrap_or(after_space);
    let len = name_start.find(|c: char| is_java_space(c) || c == '[' || c == ']').unwrap_or(name_start.len());
    (len > 0).then(|| Declaration { name: &name_start[..len], ty })
}

/// Kotlin `lineSequence()` (splits on `\r\n`, `\n`, `\r`).
fn kt_line_sequence(s: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(s);
    std::iter::from_fn(move || {
        let r = rest?;
        match r.find(['\n', '\r']) {
            Some(i) => {
                let skip = if r[i..].starts_with("\r\n") { 2 } else { 1 };
                rest = Some(&r[i + skip..]);
                Some(&r[..i])
            }
            None => {
                rest = None;
                Some(r)
            }
        }
    })
}

impl OutdatedDocumentation {
    fn type_parameter_declarations<'a>(&self, t: &'a SyntaxTree, owner: NodeId) -> Vec<Declaration<'a>> {
        if !self.match_type_parameters {
            return Vec::new();
        }
        match t.first_child_of_kind(owner, TYPE_PARAMETER_LIST) {
            Some(list) => t.children_of_kind(list, TYPE_PARAMETER).filter_map(|p| t.name(p)).map(param).collect(),
            None => Vec::new(),
        }
    }

    fn class_declarations<'a>(&self, t: &'a SyntaxTree, class: NodeId) -> Vec<Declaration<'a>> {
        let mut declarations = self.type_parameter_declarations(t, class);
        if let Some(ctor) = t.primary_constructor(class) {
            declarations.extend(self.value_parameter_declarations(t, &t.value_parameters(ctor)));
        }
        declarations
    }

    fn value_parameter_declarations<'a>(&self, t: &'a SyntaxTree, parameters: &[NodeId]) -> Vec<Declaration<'a>> {
        parameters
            .iter()
            .filter_map(|&p| {
                let name = t.name(p)?;
                let is_property_parameter = t.is_primary_constructor_parameter(p) && t.has_val_or_var(p);
                let ty = if is_property_parameter && !t.is_private(p) {
                    if self.allow_param_on_constructor_properties { DeclarationType::Any } else { DeclarationType::Property }
                } else {
                    DeclarationType::Param
                };
                Some(Declaration { name, ty })
            })
            .collect()
    }

    fn find_mismatch_reason(&self, doc: &[Declaration<'_>], element: &[Declaration<'_>]) -> Option<String> {
        let matches = |d: &Declaration<'_>, e: &Declaration<'_>| e.name == d.name && (e.ty == DeclarationType::Any || e.ty == d.ty);
        let invalid_docs: Vec<_> = doc.iter().filter(|d| !element.iter().any(|e| matches(d, e))).collect();
        let order_mismatch = self.match_declarations_order && {
            let indices: Vec<isize> = doc
                .iter()
                .map(|d| element.iter().position(|e| matches(d, e)).map_or(-1, |i| i as isize))
                .collect();
            indices.windows(2).any(|w| w[0] >= w[1])
        };
        let undocumented: Vec<_> = if self.exhaustive && doc.len() != element.len() {
            element.iter().filter(|e| !doc.iter().any(|d| matches(d, e))).collect()
        } else {
            Vec::new()
        };
        let names = |ds: &[&Declaration<'_>]| ds.iter().map(|d| format!("'{}'", d.name)).collect::<Vec<_>>().join(", ");
        if !invalid_docs.is_empty() {
            Some(format!("documented parameters {} are not present in the declaration", names(&invalid_docs)))
        } else if order_mismatch {
            Some("order of documented parameters does not match the declaration order".to_owned())
        } else if !undocumented.is_empty() {
            Some(format!("parameters {} are not documented", names(&undocumented)))
        } else {
            None
        }
    }
}

// Port of detekt-rules-comments/src/test/kotlin/dev/detekt/rules/comments/OutdatedDocumentationSpec.kt
#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_with, messages, trim_indent};

    fn check(config: &str, code: &str) -> Vec<String> {
        let findings = lint_with(super::provider(), config, &trim_indent(code));
        messages(&findings).into_iter().map(str::to_owned).collect()
    }

    fn lint(code: &str) -> Vec<String> {
        check("", code)
    }

    fn single(code: &str, reason: &str, name: &str) {
        assert_eq!(lint(code), [format!("Documentation of {name} is outdated: {reason}")]);
    }

    fn single_with(config: &str, code: &str, reason: &str, name: &str) {
        assert_eq!(check(config, code), [format!("Documentation of {name} is outdated: {reason}")]);
    }

    mod general {
        use super::*;

        #[test]
        fn should_not_report_when_doc_is_missing() {
            assert!(lint("class MyClass(someParam: String, val someProp: String)").is_empty());
        }

        #[test]
        fn should_not_report_when_doc_does_not_contain_any_property_or_param_tags() {
            let code = r#"
                /**
                 * Some class description without referring to tags or properties
                 */
                class MyClass(someParam: String, val someProp: String)
                "#;
            assert!(lint(code).is_empty());
        }
    }

    mod class {
        use super::*;

        #[test]
        fn should_not_report_when_doc_match_class_params() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 */
                class MyClass(someParam: String)
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_report_when_doc_mismatch_class_param_name() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 */
                class MyClass(otherParam: String)
                "#;
            single(code, "documented parameters 'someParam' are not present in the declaration", "MyClass");
        }

        #[test]
        fn should_report_when_doc_mismatch_class_param_list() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 * @param someSecondParam Description of param
                 */
                class MyClass(someParam: String)
                "#;
            single(code, "documented parameters 'someSecondParam' are not present in the declaration", "MyClass");
        }

        #[test]
        fn should_report_when_doc_mismatch_class_param_list_order() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 * @param otherParam Description of param
                 */
                class MyClass(otherParam: String, someParam: String)
                "#;
            single(code, "order of documented parameters does not match the declaration order", "MyClass");
        }

        #[test]
        fn should_not_report_when_doc_match_class_params_and_props() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 * @property someProp Description of property
                 */
                class MyClass(someParam: String, val someProp: String)
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_report_when_doc_match_class_params_but_mismatch_props() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 * @property someProp Description of property
                 */
                class MyClass(someParam: String, val otherProp: String)
                "#;
            single(code, "documented parameters 'someProp' are not present in the declaration", "MyClass");
        }

        #[test]
        fn should_report_when_doc_mismatch_class_params_and_match_props() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 * @property someProp Description of property
                 */
                class MyClass(otherParam: String, val someProp: String)
                "#;
            single(code, "documented parameters 'someParam' are not present in the declaration", "MyClass");
        }

        #[test]
        fn should_report_when_doc_for_constructor_is_incorrect() {
            let code = r#"
                class MyClass {
                    /**
                     * @param someParam
                     */
                    constructor(otherParam: String)
                }
                "#;
            single(code, "documented parameters 'someParam' are not present in the declaration", "MyClass");
        }

        #[test]
        fn should_not_report_when_doc_match_constructor_params() {
            let code = r#"
                class MyClass {
                    /**
                     * @param someParam
                     */
                    constructor(someParam: String)
                }
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_report_when_property_is_documented_as_param() {
            let code = r#"
                /**
                 * @property someParam Description of param
                 * @param someProp Description of property
                 */
                class MyClass(someParam: String, val someProp: String)
                "#;
            single(code, "documented parameters 'someParam', 'someProp' are not present in the declaration", "MyClass");
        }

        #[test]
        fn should_report_when_declarations_order_is_incorrect() {
            let code = r#"
                /**
                 * @property someProp Description of property
                 * @param someParam Description of param
                 */
                class MyClass(someParam: String, val someProp: String)
                "#;
            single(code, "order of documented parameters does not match the declaration order", "MyClass");
        }

        #[test]
        fn should_not_report_when_only_public_property_is_documented_in_internal_constructor() {
            let code = r#"
                /**
                 * Doc
                 * @property b desc
                 */
                class A internal constructor(val b: String)
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_not_report_when_only_property_is_documented_and_param_is_undocumented_in_internal_constructor() {
            let code = r#"
                /**
                 * Doc
                 * @property b desc
                 */
                class A internal constructor(a: String, val b: String)
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_not_report_when_only_public_property_is_documented_in_private_constructor() {
            let code = r#"
                /**
                 * Doc
                 * @property b desc
                 */
                class A private constructor(val b: String)
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_not_report_when_only_public_param_is_documented() {
            let code = r#"
                /**
                 * Doc
                 * @param b desc
                 */
                class A internal constructor(val b: String)
                "#;
            assert!(check("allowParamOnConstructorProperties: true", code).is_empty());
        }

        #[test]
        fn should_report_when_all_public_property_is_not_documented() {
            let code = r#"
                /**
                 * Doc
                 * @property a desc
                 */
                class A internal constructor(val a: String, val b: String)
                "#;
            single(code, "parameters 'b' are not documented", "A");
        }

        #[test]
        fn should_report_when_all_public_property_doc_mismatch_class_property_list_order() {
            let code = r#"
                /**
                 * Doc
                 * @property b desc
                 * @property a desc
                 */
                class A internal constructor(val a: String, val b: String)
                "#;
            single(code, "order of documented parameters does not match the declaration order", "A");
        }

        #[test]
        fn should_report_when_only_public_property_and_param_is_documented_with_missing_param() {
            let code = r#"
                /**
                 * Doc
                 * @property a desc
                 * @param b desc
                 */
                class A internal constructor(
                    val a: String,
                    b: Int,
                    c: Int,
                )
                "#;
            single(code, "parameters 'c' are not documented", "A");
        }

        #[test]
        fn should_report_when_only_param_is_not_documented_for_non_internal_or_private_constructor() {
            let code = r#"
                /**
                 * Doc
                 * @property a desc
                 */
                class A(
                    val a: String,
                    b: Int,
                    c: Int,
                )
                "#;
            single(code, "parameters 'b', 'c' are not documented", "A");
        }

        #[test]
        fn should_report_when_param_which_is_private_property_is_documented_as_property() {
            let code = r#"
                /**
                 * Doc
                 * @property a desc
                 */
                class A(
                    private val a: String,
                )
                "#;
            single(code, "documented parameters 'a' are not present in the declaration", "A");
        }

        #[test]
        fn should_not_report_internal_or_protected_property_is_documented() {
            let code = r#"
                /**
                 * Doc
                 * @property a desc
                 * @property b desc
                 */
                open class A(
                    internal val a: String,
                    protected val b: String,
                )
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_not_report_when_param_which_is_private_property_is_documented_as_param() {
            let code = r#"
                /**
                 * Doc
                 * @param a desc
                 */
                class A(
                    private val a: String,
                )
                "#;
            assert!(lint(code).is_empty());
        }
    }

    mod class_with_type_params {
        use super::*;

        #[test]
        fn should_not_report_when_doc_match_class_params() {
            let code = r#"
                /**
                 * @param T Description of type param
                 * @param someParam Description of param
                 */
                class MyClass<T>(someParam: String)
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_not_report_when_doc_match_class_params_and_no_primary_constructor() {
            let code = r#"
                /**
                 * Some description
                 * @param T Description of type param
                 */
                class MyClass<T>
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_report_when_doc_misses_type_param() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 */
                class MyClass<T>(someParam: String)
                "#;
            single(code, "parameters 'T' are not documented", "MyClass");
        }

        #[test]
        fn should_report_when_doc_mismatch_type_param_name() {
            let code = r#"
                /**
                 * @param S Description of type param
                 * @param someParam Description of param
                 */
                class MyClass<T>(someParam: String)
                "#;
            single(code, "documented parameters 'S' are not present in the declaration", "MyClass");
        }

        #[test]
        fn should_report_when_doc_mismatch_type_param_list() {
            let code = r#"
                /**
                 * @param T Description of type param
                 * @param someParam Description of param
                 */
                class MyClass<T, S>(someParam: String)
                "#;
            single(code, "parameters 'S' are not documented", "MyClass");
        }
    }

    mod function {
        use super::*;

        #[test]
        fn should_not_report_when_doc_match_function_params() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 */
                fun myFun(someParam: String) {}
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_report_when_doc_mismatch_function_param_name() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 */
                fun myFun(otherParam: String) {}
                "#;
            single(code, "documented parameters 'someParam' are not present in the declaration", "myFun");
        }
    }

    mod inline_code_descriptions {
        use super::*;

        #[test]
        fn should_not_report_when_aligned_params_are_documented_with_backtick_only_descriptions() {
            let code = r#"
                /**
                 * @param hue        `[0, 1]`
                 * @param saturation `[0, 1]`
                 * @param brightness `[0, 1]`
                 * @param alpha      `[0, 1]`
                 */
                fun fromHsb(hue: Float, saturation: Float, brightness: Float, alpha: Float) = Unit
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_not_report_when_unaligned_params_are_documented_with_backtick_only_descriptions() {
            let code = r#"
                /**
                 * @param hue `[0, 1]`
                 * @param saturation `[0, 1]`
                 */
                fun fromHsb(hue: Float, saturation: Float) = Unit
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_not_report_when_class_params_and_properties_are_documented_with_backtick_only_descriptions() {
            let code = r#"
                /**
                 * @param someParam `[0, 1]`
                 * @property someProp `[0, 1]`
                 */
                class MyClass(someParam: String, val someProp: String)
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_report_when_a_param_documented_with_backtick_only_description_is_not_present_in_the_declaration() {
            let code = r#"
                /**
                 * @param hue `[0, 1]`
                 * @param saturation `[0, 1]`
                 */
                fun fromHsb(hue: Float) = Unit
                "#;
            single(code, "documented parameters 'saturation' are not present in the declaration", "fromHsb");
        }

        #[test]
        fn should_report_when_params_documented_with_backtick_only_descriptions_have_mismatching_order() {
            let code = r#"
                /**
                 * @param saturation `[0, 1]`
                 * @param hue `[0, 1]`
                 */
                fun fromHsb(hue: Float, saturation: Float) = Unit
                "#;
            single(code, "order of documented parameters does not match the declaration order", "fromHsb");
        }

        #[test]
        fn should_report_when_not_all_params_are_documented_with_backtick_only_descriptions() {
            let code = r#"
                /**
                 * @param hue `[0, 1]`
                 * @param saturation `[0, 1]`
                 */
                fun fromHsb(hue: Float, saturation: Float, brightness: Float) = Unit
                "#;
            single(code, "parameters 'brightness' are not documented", "fromHsb");
        }

        #[test]
        fn should_not_report_param_tags_inside_fenced_code_blocks_as_documentation() {
            let code = r#"
                /**
                 * @param someParam usage:
                 * ```
                 * @param fake
                 * ```
                 */
                fun myFun(someParam: String) {}
                "#;
            assert!(lint(code).is_empty());
        }
    }

    mod function_with_type_params {
        use super::*;

        #[test]
        fn should_not_report_when_doc_match_function_params() {
            let code = r#"
                /**
                 * @param T Description of type param
                 * @param someParam Description of param
                 */
                fun <T> myFun(someParam: String) {}
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_report_when_doc_misses_type_param() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 */
                fun <T> myFun(someParam: String) {}
                "#;
            single(code, "parameters 'T' are not documented", "myFun");
        }

        #[test]
        fn should_report_when_doc_mismatch_type_param_name() {
            let code = r#"
                /**
                 * @param S Description of type param
                 * @param someParam Description of param
                 */
                fun <T> myFun(someParam: String) {}
                "#;
            single(code, "documented parameters 'S' are not present in the declaration", "myFun");
        }

        #[test]
        fn should_report_when_doc_mismatch_type_param_list() {
            let code = r#"
                /**
                 * @param T Description of type param
                 * @param someParam Description of param
                 */
                fun <T, S> myFun(someParam: String) {}
                "#;
            single(code, "parameters 'S' are not documented", "myFun");
        }

        #[test]
        fn should_report_when_not_all_type_params_are_first_declarations_of_doc() {
            let code = r#"
                /**
                 * @param T Description of type param
                 * @param someParam Description of param
                 * @param S Description of type param
                 */
                fun <T, S> myFun(someParam: String) {}
                "#;
            single(code, "order of documented parameters does not match the declaration order", "myFun");
        }
    }

    mod advanced_scenarios {
        use super::*;

        #[test]
        fn should_not_report_when_doc_match_all_signatures() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 */
                class MyClass(someParam: String) {
                    /**
                     * @param someParam Description of param
                     */
                    fun myFun(someParam: String) {}
                }
                "#;
            assert!(lint(code).is_empty());
        }

        #[test]
        fn should_report_for_every_class_and_function_with_incorrect_doc() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 */
                class MyClass(val someProp: String) {
                    /**
                     * @param someParam Description of param
                     */
                    fun myFun(someParam: String, someSecondParam: String) {}
                    /**
                     * @param someParam Description of param
                     */
                    fun myOtherFun(otherParam: String) {}
                    /**
                     * @param someParam Description of param
                     */
                    class MyNestedClass(otherParam: String)
                }
                "#;
            assert_eq!(lint(code).len(), 4);
        }
    }

    mod configuration_match_type_parameters {
        use super::*;
        const CONFIG: &str = "matchTypeParameters: false";

        #[test]
        fn should_not_report_when_class_type_parameters_mismatch_and_configuration_is_off() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 */
                class MyClass<T, S>(someParam: String)
                "#;
            assert!(check(CONFIG, code).is_empty());
        }

        #[test]
        fn should_not_report_when_function_type_parameters_mismatch_and_configuration_is_off() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 */
                fun <T, S> myFun(someParam: String) {}
                "#;
            assert!(check(CONFIG, code).is_empty());
        }
    }

    mod configuration_match_declarations_order {
        use super::*;
        const CONFIG: &str = "matchDeclarationsOrder: false";

        #[test]
        fn should_not_report_when_declarations_order_mismatch_and_configuration_is_off() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 * @param otherParam Description of param
                 */
                class MyClass(otherParam: String, someParam: String)
                "#;
            assert!(check(CONFIG, code).is_empty());
        }

        #[test]
        fn should_not_report_when_declarations_with_types_order_mismatch_and_configuration_is_off() {
            let code = r#"
                /**
                 * @param S Description of type param
                 * @param someParam Description of param
                 * @param otherParam Description of param
                 * @param T Description of param
                 */
                fun <T, S> myFun(otherParam: String, someParam: String) {}
                "#;
            assert!(check(CONFIG, code).is_empty());
        }
    }

    mod configuration_allow_param_on_constructor_properties {
        use super::*;
        const CONFIG: &str = "allowParamOnConstructorProperties: true";

        #[test]
        fn should_not_report_when_property_is_documented_as_param() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 * @param someProp Description of property
                 */
                class MyClass(someParam: String, val someProp: String)
                "#;
            assert!(check(CONFIG, code).is_empty());
        }

        #[test]
        fn should_not_report_when_internal_or_protected_property_is_documented_as_param() {
            let code = r#"
                /**
                 * @param a Description of param
                 * @param b Description of property
                 */
                open class MyClass(internal val a: String, protected val b: String)
                "#;
            assert!(check(CONFIG, code).is_empty());
        }

        #[test]
        fn should_not_report_when_property_is_documented_as_property() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 * @property someProp Description of property
                 */
                class MyClass(someParam: String, val someProp: String)
                "#;
            assert!(check(CONFIG, code).is_empty());
        }
    }

    mod configuration_match_declarations_order_and_allow_param_on_constructor_properties {
        use super::*;
        const CONFIG: &str = "matchDeclarationsOrder: false\nallowParamOnConstructorProperties: true";

        #[test]
        fn should_not_report_when_property_is_documented_as_param() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 * @param someProp Description of property
                 */
                class MyClass(someParam: String, val someProp: String)
                "#;
            assert!(check(CONFIG, code).is_empty());
        }

        #[test]
        fn should_not_report_when_property_is_documented_as_property() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 * @property someProp Description of property
                 */
                class MyClass(someParam: String, val someProp: String)
                "#;
            assert!(check(CONFIG, code).is_empty());
        }

        #[test]
        fn should_report_when_param_which_is_private_property_is_documented_as_property() {
            // The Kotlin test lints with the default `subject` here.
            let code = r#"
                /**
                 * Doc
                 * @property a desc
                 */
                class A(
                    private val a: String,
                )
                "#;
            single(code, "documented parameters 'a' are not present in the declaration", "A");
        }
    }

    mod configuration_exhaustive_off {
        use super::*;
        const CONFIG: &str = "exhaustive: false";

        #[test]
        fn should_not_report_when_not_all_params_are_documented() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 */
                fun myFun(someParam: String, otherParam: Int) {}
                "#;
            assert!(check(CONFIG, code).is_empty());
        }

        #[test]
        fn should_not_report_when_not_all_class_params_are_documented() {
            let code = r#"
                /**
                 * @param someParam Description of param
                 */
                class MyClass(someParam: String, otherParam: Int)
                "#;
            assert!(check(CONFIG, code).is_empty());
        }

        #[test]
        fn should_not_report_when_not_all_properties_are_documented() {
            let code = r#"
                /**
                 * @property someProp Description of property
                 */
                class MyClass(val someProp: String, val otherProp: Int)
                "#;
            assert!(check(CONFIG, code).is_empty());
        }

        #[test]
        fn should_report_when_documented_param_does_not_exist() {
            let code = r#"
                /**
                 * @param baz the argument to print
                 */
                fun foo(bar: Int) {}
                "#;
            single_with(CONFIG, code, "documented parameters 'baz' are not present in the declaration", "foo");
        }

        #[test]
        fn should_report_when_documented_property_does_not_exist() {
            let code = r#"
                /**
                 * @property missing Description
                 */
                class MyClass(val actual: String)
                "#;
            single_with(CONFIG, code, "documented parameters 'missing' are not present in the declaration", "MyClass");
        }

        #[test]
        fn should_report_when_documented_param_order_does_not_match_declaration_order() {
            let code = r#"
                /**
                 * @param b Description
                 * @param a Description
                 */
                fun myFun(a: String, b: Int, c: Int) {}
                "#;
            single_with(CONFIG, code, "order of documented parameters does not match the declaration order", "myFun");
        }

        #[test]
        fn should_not_report_when_documented_param_order_matches_declaration_order() {
            let code = r#"
                /**
                 * @param a Description
                 * @param c Description
                 */
                fun myFun(a: String, b: Int, c: Int) {}
                "#;
            assert!(check(CONFIG, code).is_empty());
        }

        #[test]
        fn should_not_report_when_not_all_type_params_are_documented() {
            let code = r#"
                /**
                 * @param T Description of type param
                 * @param someParam Description of param
                 */
                fun <T, S> myFun(someParam: String) {}
                "#;
            assert!(check(CONFIG, code).is_empty());
        }

        #[test]
        fn should_report_when_documented_type_param_does_not_exist() {
            let code = r#"
                /**
                 * @param X Description of type param
                 * @param someParam Description of param
                 */
                fun <T> myFun(someParam: String) {}
                "#;
            single_with(CONFIG, code, "documented parameters 'X' are not present in the declaration", "myFun");
        }

        #[test]
        fn should_not_report_when_doc_is_empty_and_params_exist() {
            let code = r#"
                /**
                 * Some description
                 */
                fun myFun(someParam: String, otherParam: Int) {}
                "#;
            assert!(check(CONFIG, code).is_empty());
        }
    }

    mod configuration_exhaustive_off_and_match_declarations_order_off {
        use super::*;

        #[test]
        fn should_not_report_when_documented_param_order_does_not_match_declaration_order() {
            let code = r#"
                /**
                 * @param b Description
                 * @param a Description
                 */
                fun myFun(a: String, b: Int, c: Int) {}
                "#;
            assert!(check("exhaustive: false\nmatchDeclarationsOrder: false", code).is_empty());
        }
    }
}
