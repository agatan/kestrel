//! Port of ktlint-ruleset-standard/src/main/kotlin/com/pinterest/ktlint/ruleset/standard/rules/BackingPropertyNamingRule.kt
//! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
//! Modified: translated to Rust.
//!
//! Wrapper metadata from detekt-rules-ktlint-wrapper BackingPropertyNaming.kt (detekt contributors; Apache License 2.0).

use std::sync::LazyLock;

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};
use regex::Regex;

use super::class_name::regex_ignoring_diacritics_and_strokes_on_letters;
use super::common::{code_style, emit, CodeStyle, RULE_SET};
use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "BackingPropertyNaming",
            rule_set: RULE_SET,
            description: "Reports incorrect property name.",
            active_by_default: true,
            requires_types: false,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            Box::new(BackingPropertyNaming {
                meta: meta.clone(),
                code_style: code_style(config),
            })
        },
    }
}

static BACKING_PROPERTY_LOWER_CAMEL_CASE_REGEXP: LazyLock<Regex> =
    LazyLock::new(|| regex_ignoring_diacritics_and_strokes_on_letters("_[a-z][a-zA-Z0-9]*"));

struct BackingPropertyNaming {
    meta: RuleMeta,
    /// `CODE_STYLE_PROPERTY`.
    code_style: CodeStyle,
}

impl Rule for BackingPropertyNaming {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let tree = ctx.tree;
        for &property in ctx.nodes(PROPERTY) {
            let Some(identifier) = tree.find_child(property, IDENTIFIER) else {
                continue;
            };
            let text = tree.node_text(identifier);
            // A local property named "_" expresses that a value is intentionally unused (KEEP-0412).
            // Overridden properties can only be changed by changing the base property.
            if !text.starts_with('_')
                || text.len() == 1
                || tree.has_modifier(property, OVERRIDE_KEYWORD)
            {
                continue;
            }
            self.visit_backing_property(ctx, property, identifier);
        }
    }
}

impl BackingPropertyNaming {
    /// `visitBackingProperty`; `property` is `identifier.parent`.
    fn visit_backing_property(
        &self,
        ctx: &mut FileContext<'_>,
        property: NodeId,
        identifier: NodeId,
    ) {
        let tree = ctx.tree;
        let text = tree.node_text(identifier);
        let offset = tree.start(identifier);
        if !BACKING_PROPERTY_LOWER_CAMEL_CASE_REGEXP.is_match(text) {
            emit(
                ctx,
                property,
                offset,
                "Backing property should start with underscore followed by lower camel case",
            );
        }

        if !tree.has_modifier(property, PRIVATE_KEYWORD)
            && !is_declared_in_private_companion_object(tree, property)
        {
            emit(
                ctx,
                property,
                offset,
                "Backing property not allowed when 'private' modifier is missing",
            );
        }

        // A backing property can only exist when a correlated public property or function exists
        match find_correlated_property_or_function(tree, identifier) {
            None => emit(
                ctx,
                property,
                offset,
                "Backing property is only allowed when a matching property or function exists",
            ),
            Some(correlated) => {
                if self.code_style != CodeStyle::AndroidStudio && !is_public(tree, correlated) {
                    emit(
                        ctx,
                        property,
                        offset,
                        "Backing property is only allowed when the matching property or function is public",
                    );
                }
            }
        }
    }
}

/// `identifier.isDeclaredInPrivateCompanionObject()`:
/// `parent(PROPERTY).parent.findCompanionObject()?.parent(MODIFIER_LIST)?.parent?.hasModifier(PRIVATE)`.
fn is_declared_in_private_companion_object(tree: &SyntaxTree, property: NodeId) -> bool {
    tree.parent(property)
        .and_then(|p| find_companion_object(tree, p))
        .and_then(|companion| tree.parent(companion))
        .and_then(|modifier_list| tree.parent(modifier_list))
        .is_some_and(|object| tree.has_modifier(object, PRIVATE_KEYWORD))
}

/// `findCompanionObject()`: the COMPANION_KEYWORD of the object declaration owning `node`
/// (normally a CLASS_BODY).
fn find_companion_object(tree: &SyntaxTree, node: NodeId) -> Option<NodeId> {
    let parent = tree
        .parent(node)
        .filter(|p| tree.kind(*p) == OBJECT_DECLARATION)?;
    let modifier_list = tree.find_child(parent, MODIFIER_LIST)?;
    tree.find_child(modifier_list, COMPANION_KEYWORD)
}

/// `findParentByType(CLASS_BODY)`.
fn enclosing_class_body(tree: &SyntaxTree, node: NodeId) -> Option<NodeId> {
    tree.ancestor_of_kind(node, CLASS_BODY)
}

fn find_correlated_property_or_function(tree: &SyntaxTree, identifier: NodeId) -> Option<NodeId> {
    let text = tree.node_text(identifier);
    let property_name = text.strip_prefix('_').unwrap_or(text);
    find_correlated(tree, identifier, |body| {
        find_property_with_name(tree, body, property_name)
    })
    .or_else(|| {
        // `"get${capitalizeFirstChar()}"` (`replaceFirstChar { it.uppercase() }`)
        let mut chars = property_name.chars();
        let mut function_name = String::from("get");
        if let Some(first) = chars.next() {
            function_name.extend(first.to_uppercase());
            function_name.push_str(chars.as_str());
        }
        find_correlated(tree, identifier, |body| {
            find_function_with_name(tree, body, &function_name)
        })
    })
}

/// Search in the enclosing class body, and if that is the body of a companion object, in the
/// class body where the companion object is defined.
fn find_correlated(
    tree: &SyntaxTree,
    identifier: NodeId,
    find: impl Fn(NodeId) -> Option<NodeId>,
) -> Option<NodeId> {
    let class_body = enclosing_class_body(tree, identifier)?;
    find(class_body).or_else(|| {
        find_companion_object(tree, class_body)
            .and_then(|companion| enclosing_class_body(tree, companion))
            .and_then(&find)
    })
}

fn find_property_with_name(tree: &SyntaxTree, class_body: NodeId, name: &str) -> Option<NodeId> {
    tree.children(class_body)
        .filter(|&c| tree.kind(c) == PROPERTY)
        .filter_map(|c| tree.find_child(c, IDENTIFIER))
        .find(|&id| tree.node_text(id) == name)
        .and_then(|id| tree.parent(id))
}

fn find_function_with_name(tree: &SyntaxTree, class_body: NodeId, name: &str) -> Option<NodeId> {
    tree.children(class_body)
        .filter(|&c| tree.kind(c) == FUN)
        .filter(|&c| has_non_empty_parameter_list(tree, c))
        .filter_map(|c| tree.find_child(c, IDENTIFIER))
        .find(|&id| tree.node_text(id) == name)
        .and_then(|id| tree.parent(id))
}

/// `hasNonEmptyParameterList()`; despite its name ktlint returns true when the parameter list
/// has *no* parameters.
fn has_non_empty_parameter_list(tree: &SyntaxTree, function: NodeId) -> bool {
    tree.find_child(function, VALUE_PARAMETER_LIST)
        .is_some_and(|list| tree.children(list).all(|c| tree.kind(c) != VALUE_PARAMETER))
}

fn is_public(tree: &SyntaxTree, node: NodeId) -> bool {
    !tree.has_modifier(node, PRIVATE_KEYWORD)
        && !tree.has_modifier(node, PROTECTED_KEYWORD)
        && !tree.has_modifier(node, INTERNAL_KEYWORD)
}

#[cfg(test)]
#[allow(unused_variables, unused_imports)] // converted ktlint tests keep the original variable layout
mod tests {
    //! Port of ktlint-ruleset-standard/src/test/kotlin/com/pinterest/ktlint/ruleset/standard/rules/BackingPropertyNamingRuleTest.kt
    //! from ktlint (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko; MIT License).
    //! Modified: translated to Rust.

    use crate::rules::ktlint::test_support::lint;

    const ID: &str = "BackingPropertyNaming";

    /// Given a backing property defined as normal class member > Given a correlated property > Given the correlated property is defined as class member then do not emit
    #[test]
    fn given_a_correlated_property_given_the_correlated_property_is_defined_as_class_member_then() {
        {
            // propertyName = 'foo'
            let code = r#"class Foo {
    private var _foo = "some-value"

    val foo: String
        get() = _foo
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // propertyName = 'føø'
            let code = r#"class Foo {
    private var _føø = "some-value"

    val føø: String
        get() = _føø
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
    }

    /// Given a backing property defined as normal class member > Given a correlated property > Given that the correlated property is implicitly public then do not emit
    #[test]
    fn given_a_correlated_property_given_that_the_correlated_property_is_implicitly_public_then_d()
    {
        let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    val elementList: List<Element>
        get() = _elementList
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a backing property defined as normal class member > Given a correlated property > Given that the correlated property is explicitly public then do not emit
    #[test]
    fn given_a_correlated_property_given_that_the_correlated_property_is_explicitly_public_then_d()
    {
        let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    public val elementList: List<Element>
        get() = _elementList
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a backing property defined as normal class member > Given a correlated property > Given ktlint_official code style, and the correlated property is non-public then emit
    #[test]
    fn given_a_correlated_property_given_ktlint_official_code_style_and_the_correlated_property_i()
    {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    private val elementList: List<Element>
        get() = _elementList
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                2,
                17,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    protected val elementList: List<Element>
        get() = _elementList
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                2,
                17,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    internal val elementList: List<Element>
        get() = _elementList
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                2,
                17,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
    }

    /// Given a backing property defined as normal class member > Given a correlated property > Given intellij_idea code style, and the correlated property is non-public then emit
    #[test]
    fn given_a_correlated_property_given_intellij_idea_code_style_and_the_correlated_property_is() {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    private val elementList: List<Element>
        get() = _elementList
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                2,
                17,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    protected val elementList: List<Element>
        get() = _elementList
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                2,
                17,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    internal val elementList: List<Element>
        get() = _elementList
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                2,
                17,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
    }

    /// Given a backing property defined as normal class member > Given a correlated property > Given android_studio code style, and the correlated property is non-public then do not emit
    #[test]
    fn given_a_correlated_property_given_android_studio_code_style_and_the_correlated_property_is()
    {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    private val elementList: List<Element>
        get() = _elementList
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    protected val elementList: List<Element>
        get() = _elementList
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    internal val elementList: List<Element>
        get() = _elementList
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
    }

    /// Given a backing property defined as normal class member > Given a co=related function > Given a valid backing property then do not emit
    #[test]
    fn given_a_co_related_function_given_a_valid_backing_property_then_do_not_emit() {
        {
            let code = r#"class Foo {
    private var _foo = "some-value"

    fun getFoo(): String = _foo
}"#;
            lint(ID, code).assert_no_violations();
        }
        {
            let code = r#"class Foo {
    private var _føø = "some-value"

    fun getFøø(): String = _føø
}"#;
            lint(ID, code).assert_no_violations();
        }
    }

    /// Given a backing property defined as normal class member > Given a co=related function > Given that the correlated function is implicitly public then do not emit
    #[test]
    fn given_a_co_related_function_given_that_the_correlated_function_is_implicitly_public_then_d()
    {
        let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    fun getElementList(): List<Element> = _elementList
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a backing property defined as normal class member > Given a co=related function > Given that the correlated function is explicitly public then do not emit
    #[test]
    fn given_a_co_related_function_given_that_the_correlated_function_is_explicitly_public_then_d()
    {
        let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    public fun getElementList(): List<Element> = _elementList
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a backing property defined as normal class member > Given a co=related function > Given ktlint_official code style, and the correlated function is non-public then emit
    #[test]
    fn given_a_co_related_function_given_ktlint_official_code_style_and_the_correlated_function_i()
    {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    private fun getElementList(): List<Element> = _elementList
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                2,
                17,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    protected fun getElementList(): List<Element> = _elementList
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                2,
                17,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    internal fun getElementList(): List<Element> = _elementList
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                2,
                17,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
    }

    /// Given a backing property defined as normal class member > Given a co=related function > Given intellij_idea code style, and the correlated function is non-public then emit
    #[test]
    fn given_a_co_related_function_given_intellij_idea_code_style_and_the_correlated_function_is() {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    private fun getElementList(): List<Element> = _elementList
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                2,
                17,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    protected fun getElementList(): List<Element> = _elementList
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                2,
                17,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    internal fun getElementList(): List<Element> = _elementList
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                2,
                17,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
    }

    /// Given a backing property defined as normal class member > Given a co=related function > Given android_studio code style, and the correlated function is non-public then do not emit
    #[test]
    fn given_a_co_related_function_given_android_studio_code_style_and_the_correlated_function_is()
    {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    private fun getElementList(): List<Element> = _elementList
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    protected fun getElementList(): List<Element> = _elementList
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    internal fun getElementList(): List<Element> = _elementList
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
    }

    /// Given a backing property defined as normal class member > Given a co=related function > Given that the correlated function has at least 1 parameter then emit
    #[test]
    fn given_a_co_related_function_given_that_the_correlated_function_has_at_least_1_parameter_th()
    {
        let code = r#"class Foo {
    private val _elementList = mutableListOf<Element>()

    fun getElementList(bar: String): List<Element> = _elementList + bar
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(
            2,
            17,
            "Backing property is only allowed when a matching property or function exists",
        )]);
    }

    /// Given a private backing property defined in a non-private companion object > Given a correlated property > Given the correlated property is defined as class member then do not emit
    #[test]
    fn given_a_correlated_property_given_the_correlated_property_is_defined_as_class_member_then_2()
    {
        {
            // propertyName = 'foo'
            let code = r#"class Foo {
    val foo: String
        get() = _foo

    companion object {
        private var _foo = "some-value"
    }
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // propertyName = 'føø'
            let code = r#"class Foo {
    val føø: String
        get() = _føø

    companion object {
        private var _føø = "some-value"
    }
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
    }

    /// Given a private backing property defined in a non-private companion object > Given a correlated property > Given that the correlated property is implicitly public then do not emit
    #[test]
    fn given_a_correlated_property_given_that_the_correlated_property_is_implicitly_public_then_d_2(
    ) {
        let code = r#"class Foo {
    val elementList: List<Element>
        get() = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a private backing property defined in a non-private companion object > Given a correlated property > Given that the correlated property is explicitly public then do not emit
    #[test]
    fn given_a_correlated_property_given_that_the_correlated_property_is_explicitly_public_then_d_2(
    ) {
        let code = r#"class Foo {
    public val elementList: List<Element>
        get() = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a private backing property defined in a non-private companion object > Given a correlated property > Given ktlint_official code style, and the correlated property is non-public then emit
    #[test]
    fn given_a_correlated_property_given_ktlint_official_code_style_and_the_correlated_property_i_2(
    ) {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private val elementList: List<Element>
        get() = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                6,
                21,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    protected val elementList: List<Element>
        get() = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                6,
                21,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    internal val elementList: List<Element>
        get() = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                6,
                21,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
    }

    /// Given a private backing property defined in a non-private companion object > Given a correlated property > Given intellij_idea code style, and the correlated property is non-public then emit
    #[test]
    fn given_a_correlated_property_given_intellij_idea_code_style_and_the_correlated_property_is_2()
    {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private val elementList: List<Element>
        get() = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                6,
                21,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    protected val elementList: List<Element>
        get() = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                6,
                21,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    internal val elementList: List<Element>
        get() = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                6,
                21,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
    }

    /// Given a private backing property defined in a non-private companion object > Given a correlated property > Given android_studio code style, and the correlated property is non-public then do not emit
    #[test]
    fn given_a_correlated_property_given_android_studio_code_style_and_the_correlated_property_is_2(
    ) {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private val elementList: List<Element>
        get() = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    protected val elementList: List<Element>
        get() = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    internal val elementList: List<Element>
        get() = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
    }

    /// Given a private backing property defined in a non-private companion object > Given a co=related function > Given a valid backing property then do not emit
    #[test]
    fn given_a_co_related_function_given_a_valid_backing_property_then_do_not_emit_2() {
        {
            let code = r#"class Foo {
    fun getFoo(): String = _foo

    companion object {
        private var _foo = "some-value"
    }
}"#;
            lint(ID, code).assert_no_violations();
        }
        {
            let code = r#"class Foo {
    fun getFøø(): String = _føø

    companion object {
        private var _føø = "some-value"
    }
}"#;
            lint(ID, code).assert_no_violations();
        }
    }

    /// Given a private backing property defined in a non-private companion object > Given a co=related function > Given that the correlated function is implicitly public then do not emit
    #[test]
    fn given_a_co_related_function_given_that_the_correlated_function_is_implicitly_public_then_d_2(
    ) {
        let code = r#"class Foo {
    fun getElementList(): List<Element> = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a private backing property defined in a non-private companion object > Given a co=related function > Given that the correlated function is explicitly public then do not emit
    #[test]
    fn given_a_co_related_function_given_that_the_correlated_function_is_explicitly_public_then_d_2(
    ) {
        let code = r#"class Foo {
    public fun getElementList(): List<Element> = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a private backing property defined in a non-private companion object > Given a co=related function > Given ktlint_official code style, and the correlated function is non-public then emit
    #[test]
    fn given_a_co_related_function_given_ktlint_official_code_style_and_the_correlated_function_i_2(
    ) {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private fun getElementList(): List<Element> = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                5,
                21,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    protected fun getElementList(): List<Element> = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                5,
                21,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    internal fun getElementList(): List<Element> = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                5,
                21,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
    }

    /// Given a private backing property defined in a non-private companion object > Given a co=related function > Given intellij_idea code style, and the correlated function is non-public then emit
    #[test]
    fn given_a_co_related_function_given_intellij_idea_code_style_and_the_correlated_function_is_2()
    {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private fun getElementList(): List<Element> = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                5,
                21,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    protected fun getElementList(): List<Element> = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                5,
                21,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    internal fun getElementList(): List<Element> = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                5,
                21,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
    }

    /// Given a private backing property defined in a non-private companion object > Given a co=related function > Given android_studio code style, and the correlated function is non-public then do not emit
    #[test]
    fn given_a_co_related_function_given_android_studio_code_style_and_the_correlated_function_is_2(
    ) {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private fun getElementList(): List<Element> = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    protected fun getElementList(): List<Element> = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    internal fun getElementList(): List<Element> = _elementList

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
    }

    /// Given a private backing property defined in a non-private companion object > Given a co=related function > Given that the correlated function has at least 1 parameter then emit
    #[test]
    fn given_a_co_related_function_given_that_the_correlated_function_has_at_least_1_parameter_th_2(
    ) {
        let code = r#"class Foo {
    fun getElementList(bar: String): List<Element> = _elementList + bar

    companion object {
        private val _elementList = mutableListOf<Element>()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(
            5,
            21,
            "Backing property is only allowed when a matching property or function exists",
        )]);
    }

    /// Given a backing property defined in a private companion object > Given a correlated property > Given the correlated property is defined as class member then do not emit
    #[test]
    fn given_a_correlated_property_given_the_correlated_property_is_defined_as_class_member_then_3()
    {
        {
            // propertyName = 'foo'
            let code = r#"class Foo {
    val foo: String
        get() = _foo

    private companion object {
        var _foo = "some-value"
    }
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
        {
            // propertyName = 'føø'
            let code = r#"class Foo {
    val føø: String
        get() = _føø

    private companion object {
        var _føø = "some-value"
    }
}"#;
            let t = lint(ID, code);
            t.assert_no_violations();
        }
    }

    /// Given a backing property defined in a private companion object > Given a correlated property > Given that the correlated property is implicitly public then do not emit
    #[test]
    fn given_a_correlated_property_given_that_the_correlated_property_is_implicitly_public_then_d_3(
    ) {
        let code = r#"class Foo {
    val elementList: List<Element>
        get() = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a backing property defined in a private companion object > Given a correlated property > Given that the correlated property is explicitly public then do not emit
    #[test]
    fn given_a_correlated_property_given_that_the_correlated_property_is_explicitly_public_then_d_3(
    ) {
        let code = r#"class Foo {
    public val elementList: List<Element>
        get() = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a backing property defined in a private companion object > Given a correlated property > Given ktlint_official code style, and the correlated property is non-public then emit
    #[test]
    fn given_a_correlated_property_given_ktlint_official_code_style_and_the_correlated_property_i_3(
    ) {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private val elementList: List<Element>
        get() = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                6,
                13,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    protected val elementList: List<Element>
        get() = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                6,
                13,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    internal val elementList: List<Element>
        get() = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                6,
                13,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
    }

    /// Given a backing property defined in a private companion object > Given a correlated property > Given intellij_idea code style, and the correlated property is non-public then emit
    #[test]
    fn given_a_correlated_property_given_intellij_idea_code_style_and_the_correlated_property_is_3()
    {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private val elementList: List<Element>
        get() = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                6,
                13,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    protected val elementList: List<Element>
        get() = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                6,
                13,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    internal val elementList: List<Element>
        get() = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                6,
                13,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
    }

    /// Given a backing property defined in a private companion object > Given a correlated property > Given android_studio code style, and the correlated property is non-public then do not emit
    #[test]
    fn given_a_correlated_property_given_android_studio_code_style_and_the_correlated_property_is_3(
    ) {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private val elementList: List<Element>
        get() = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    protected val elementList: List<Element>
        get() = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    internal val elementList: List<Element>
        get() = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
    }

    /// Given a backing property defined in a private companion object > Given a co=related function > Given a valid backing property then do not emit
    #[test]
    fn given_a_co_related_function_given_a_valid_backing_property_then_do_not_emit_3() {
        {
            let code = r#"class Foo {
    fun getFoo(): String = _foo

    private companion object {
        var _foo = "some-value"
    }
}"#;
            lint(ID, code).assert_no_violations();
        }
        {
            let code = r#"class Foo {
    fun getFøø(): String = _føø

    private companion object {
        var _føø = "some-value"
    }
}"#;
            lint(ID, code).assert_no_violations();
        }
    }

    /// Given a backing property defined in a private companion object > Given a co=related function > Given that the correlated function is implicitly public then do not emit
    #[test]
    fn given_a_co_related_function_given_that_the_correlated_function_is_implicitly_public_then_d_3(
    ) {
        let code = r#"class Foo {
    fun getElementList(): List<Element> = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a backing property defined in a private companion object > Given a co=related function > Given that the correlated function is explicitly public then do not emit
    #[test]
    fn given_a_co_related_function_given_that_the_correlated_function_is_explicitly_public_then_d_3(
    ) {
        let code = r#"class Foo {
    public fun getElementList(): List<Element> = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Given a backing property defined in a private companion object > Given a co=related function > Given ktlint_official code style, and the correlated function is non-public then emit
    #[test]
    fn given_a_co_related_function_given_ktlint_official_code_style_and_the_correlated_function_i_3(
    ) {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private fun getElementList(): List<Element> = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                5,
                13,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    protected fun getElementList(): List<Element> = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                5,
                13,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    internal fun getElementList(): List<Element> = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("ktlint_official");
            t.assert_violations(&[(
                5,
                13,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
    }

    /// Given a backing property defined in a private companion object > Given a co=related function > Given intellij_idea code style, and the correlated function is non-public then emit
    #[test]
    fn given_a_co_related_function_given_intellij_idea_code_style_and_the_correlated_function_is_3()
    {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private fun getElementList(): List<Element> = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                5,
                13,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    protected fun getElementList(): List<Element> = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                5,
                13,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    internal fun getElementList(): List<Element> = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("intellij_idea");
            t.assert_violations(&[(
                5,
                13,
                "Backing property is only allowed when the matching property or function is public",
            )]);
        }
    }

    /// Given a backing property defined in a private companion object > Given a co=related function > Given android_studio code style, and the correlated function is non-public then do not emit
    #[test]
    fn given_a_co_related_function_given_android_studio_code_style_and_the_correlated_function_is_3(
    ) {
        {
            // modifier = 'private'
            let code = r#"class Foo {
    private fun getElementList(): List<Element> = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
        {
            // modifier = 'protected'
            let code = r#"class Foo {
    protected fun getElementList(): List<Element> = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
        {
            // modifier = 'internal'
            let code = r#"class Foo {
    internal fun getElementList(): List<Element> = _elementList

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
            let t = lint(ID, code).code_style("android_studio");
            t.assert_no_violations();
        }
    }

    /// Given a backing property defined in a private companion object > Given a co=related function > Given that the correlated function has at least 1 parameter then emit
    #[test]
    fn given_a_co_related_function_given_that_the_correlated_function_has_at_least_1_parameter_th_3(
    ) {
        let code = r#"class Foo {
    fun getElementList(bar: String): List<Element> = _elementList + bar

    private companion object {
        val _elementList = mutableListOf<Element>()
    }
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[(
            5,
            13,
            "Backing property is only allowed when a matching property or function exists",
        )]);
    }

    #[test]
    fn ktlint_allowed_examples() {
        let code = r#"class Bar {
    // Backing property
    private val _elementList = mutableListOf<Element>()
    val elementList: List<Element>
        get() = _elementList

    // Backing property defined in companion object
    val elementList2: List<Element>
        get() = _elementList2

    companion object {
        private val _elementList2 = mutableListOf<Element>()
    }
}"#;
        lint(ID, code).assert_no_violations();
    }

    #[test]
    fn ktlint_disallowed_examples() {
        let code = r#"class Bar1 {
    // Incomplete backing property as public property 'elementList' or function `getElementList` is missing
    private val _elementList = mutableListOf<Element>()
}
class Bar2 {
    // Invalid backing property as '_elementList' is not a private property
    val _elementList = mutableListOf<Element>()
    val elementList: List<Element>
        get() = _elementList2
}
class Bar3 {
    // Invalid backing property as 'elementList' is not a public property
    // Note: code below is allowed in `android_studio` code style!
    private val _elementList = mutableListOf<Element>()
    internal val elementList: List<Element>
        get() = _elementList2
}"#;
        lint(ID, code).assert_violations(&[
            (3, 17, "Backing property is only allowed when a matching property or function exists"),
            (7, 9, "Backing property not allowed when 'private' modifier is missing"),
            (14, 17, "Backing property is only allowed when the matching property or function is public"),
        ]);
    }

    #[test]
    fn wrapper_default_code_style_is_intellij_idea() {
        // Under detekt the rule set `code_style` defaults to `intellij_idea`; only
        // `android_studio` allows non-public correlated properties.
        let code = "class Foo {\n    private val _foo = 1\n    internal val foo: Int\n        get() = _foo\n}";
        lint(ID, code).code_style("intellij_idea").assert_violations(&[(
            2,
            17,
            "Backing property is only allowed when the matching property or function is public",
        )]);
        lint(ID, code).code_style("android_studio").assert_no_violations();
    }

    /// Given a property with a disallowed name which is suppressed
    // ktlint's own suppression ids and the IntelliJ inspection ids it maps to this rule do not apply
    // under the detekt wrapper (only the detekt rule id and configured aliases do).
    #[test]
    fn given_a_property_with_a_disallowed_name_which_is_suppressed() {
        for suppression_name in [
            "ktlint:standard:backing-property-naming",
            "PropertyName",
            "ObjectPropertyName",
        ] {
            let code = format!("@Suppress(\"{suppression_name}\")\nval _foo = Foo()");
            lint(ID, &code).assert_violations(&[
                (
                    2,
                    5,
                    "Backing property not allowed when 'private' modifier is missing",
                ),
                (
                    2,
                    5,
                    "Backing property is only allowed when a matching property or function exists",
                ),
            ]);
        }
        lint(ID, "@Suppress(\"BackingPropertyNaming\")\nval _foo = Foo()").assert_no_violations();
    }

    /// Given a property name suppressed via 'PropertyName' then also suppress the ktlint violation
    #[test]
    fn given_a_property_name_suppressed_via_propertyname_then_also_suppress_the_ktlint_violation() {
        let code = r#"class Foo {
    @Suppress("PropertyName")
    var FOO = "foo"
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2748 - Given an override property with name starting with '_' then do not report a violation
    #[test]
    fn issue_2748_given_an_override_property_with_name_starting_with_then_do_not_report_a_violati()
    {
        let code = r#"// The property "__foo" in example below can be defined in an external dependency, which can not be changed. Even in case it is
// a (internal) dependency that can be changed, the violation should only be reported at the base property, but on the overrides
val fooBar =
    object : FooBar {
        override val __foo = "foo"
    }"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }

    /// Issue 2779 - Given a property name suppressed via 'LocalVariableName' then also suppress the ktlint violation
    // `LocalVariableName` is an IntelliJ inspection id mapped by ktlint; detekt does not honour it.
    #[test]
    fn issue_2779_given_a_property_name_suppressed_via_localvariablename_then_also_suppress_the_k()
    {
        let code = r#"@Suppress("LocalVariableName")
fun test() {
    val _test = "test"
    println(_test)
}"#;
        let t = lint(ID, code);
        t.assert_violations(&[
            (
                3,
                9,
                "Backing property not allowed when 'private' modifier is missing",
            ),
            (
                3,
                9,
                "Backing property is only allowed when a matching property or function exists",
            ),
        ]);
    }

    /// Issue 3166 - Allow local properties with name '_'
    #[test]
    fn issue_3166_allow_local_properties_with_name() {
        let code = r#"// https://github.com/Kotlin/KEEP/blob/main/proposals/KEEP-0412-underscores-for-local-variables.md
fun underscore() {
    val _ = functionWhichReturnsValueWhichIsNotRelevantOnThisCallSite()
}"#;
        let t = lint(ID, code);
        t.assert_no_violations();
    }
}
