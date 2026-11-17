//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/NoNameShadowing.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;
use ktrs_semantic::Semantic;
use ktrs_syntax::{NodeId, SyntaxTree};

pub fn provider() -> crate::rule::RuleProvider {
    crate::rule::RuleProvider {
        meta: crate::rule::RuleMeta {
            id: "NoNameShadowing",
            rule_set: "naming",
            description: "Disallow shadowing variable declarations.",
            active_by_default: true,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config| Box::new(NoNameShadowing { meta: meta.clone(), detekt1: crate::detekt1::emulates_1x(config) }),
    }
}

struct NoNameShadowing {
    meta: crate::rule::RuleMeta,
    /// detekt 1.23.8's rule: [`detekt1_findings`].
    detekt1: bool,
}

impl crate::rule::Rule for NoNameShadowing {
    fn meta(&self) -> &crate::rule::RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut crate::rule::FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let found = if self.detekt1 { detekt1_findings(ctx, sem) } else { findings(ctx, sem) };
        for (n, m) in found {
            if t.kind(n) == IDENTIFIER {
                let owner = t.parent(n).unwrap_or(n);
                let r = t.node(n);
                ctx.report_range(owner, r.start, r.end, m);
            } else {
                ctx.report(n, m);
            }
        }
    }
}

fn findings(ctx: &crate::rule::FileContext<'_>, sem: Semantic<'_>) -> Vec<(NodeId, String)> {
    let t = ctx.tree;
    let mut found: Vec<(NodeId, String)> = Vec::new();
    for &p in ctx.nodes(PROPERTY) {
        check_name_shadowing(t, sem, p, p, &mut found);
    }
    for &e in ctx.nodes(DESTRUCTURING_DECLARATION_ENTRY) {
        if let Some(parent) = t.parent(e) {
            check_name_shadowing(t, sem, e, parent, &mut found);
        }
    }
    for &param in ctx.nodes(VALUE_PARAMETER) {
        // A lambda's parameter, else the function (or the class of a primary constructor).
        let lambda = t.parent(param).and_then(|l| t.parent(l)).and_then(|f| t.parent(f)).filter(|l| t.kind(*l) == LAMBDA_EXPRESSION);
        let start = lambda.or_else(|| {
            let f = std::iter::successors(t.parent(param), |x| t.parent(*x)).find(|x| matches!(t.kind(*x), FUN | FUNCTION_LITERAL | PRIMARY_CONSTRUCTOR | SECONDARY_CONSTRUCTOR))?;
            if t.kind(f) == PRIMARY_CONSTRUCTOR {
                std::iter::successors(t.parent(param), |x| t.parent(*x)).find(|x| t.kind(*x) == CLASS)
            } else {
                Some(f)
            }
        });
        if let Some(start) = start {
            check_name_shadowing(t, sem, param, start, &mut found);
        }
    }
    for &lambda in ctx.nodes(LAMBDA_EXPRESSION) {
        if has_implicit_parameter_reference(t, sem, lambda) && t.strict_parent_of_kinds(lambda, &[LAMBDA_EXPRESSION]).is_some_and(|p| has_implicit_parameter(t, sem, p)) {
            found.push((lambda, "Name shadowed: implicit lambda parameter 'it'".to_owned()));
        }
    }
    found
}

/// detekt 1.23.8's `NoNameShadowing` (`io.gitlab.arturbosch.detekt.rules.naming.NoNameShadowing`):
/// a declaration is reported when K1 reports `NAME_SHADOWING` on it, a lambda when it refers
/// to its own implicit `it` directly (`isImplicitParameterReference`: the reference's strict
/// parent lambda is the lambda) inside a lambda with an implicit parameter.
fn detekt1_findings(ctx: &crate::rule::FileContext<'_>, sem: Semantic<'_>) -> Vec<(NodeId, String)> {
    let t = ctx.tree;
    let mut found = Vec::new();
    let mut check = |d: NodeId| {
        let Some(name_id) = t.name_identifier(d) else { return };
        let name = t.node_text(name_id);
        if name != "_" && k1_shadows(t, sem, d, name) {
            found.push((name_id, format!("Name shadowed: {name}")));
        }
    };
    for &p in ctx.nodes(PROPERTY) {
        if t.is_local(p) {
            check(p);
        }
    }
    for &e in ctx.nodes(DESTRUCTURING_DECLARATION_ENTRY) {
        // Local destructuring declarations and loop variables, not destructured lambda
        // parameters (K1 does not check those).
        let decl = t.parent(e);
        let holder = decl.and_then(|d| t.parent(d));
        let checked = holder.is_some_and(|h| match t.kind(h) {
            BLOCK => true,
            VALUE_PARAMETER => t.parent(h).is_some_and(|f| t.kind(f) == FOR),
            _ => false,
        });
        if checked {
            check(e);
        }
    }
    for &param in ctx.nodes(VALUE_PARAMETER) {
        // Loop variables and lambda parameters; K1 does not check the parameters of
        // functions, constructors, accessors and catch clauses.
        let parent = t.parent(param);
        let checked = parent.is_some_and(|p| t.kind(p) == FOR || (t.kind(p) == VALUE_PARAMETER_LIST && t.parent(p).is_some_and(|f| t.kind(f) == FUNCTION_LITERAL)));
        if checked {
            check(param);
        }
    }
    for &lambda in ctx.nodes(LAMBDA_EXPRESSION) {
        if has_direct_implicit_parameter_reference(t, sem, lambda) && t.strict_parent_of_kinds(lambda, &[LAMBDA_EXPRESSION]).is_some_and(|p| has_implicit_parameter(t, sem, p)) {
            found.push((lambda, "Name shadowed: implicit lambda parameter 'it'".to_owned()));
        }
    }
    found
}

/// K1's `ExpressionTypingUtils.checkVariableShadowing`: a local variable or parameter named
/// `name` is in scope at `declaration` (`findLocalVariable`: declared earlier in an enclosing
/// block, a parameter of an enclosing function, lambda (also its implicit `it`), accessor or
/// catch clause, a loop variable or `when` subject), also across local and anonymous classes.
/// Primary constructor parameters and properties are not local variables.
fn k1_shadows(t: &SyntaxTree, sem: Semantic<'_>, declaration: NodeId, name: &str) -> bool {
    let mut child = declaration;
    for scope in ancestors(t, declaration) {
        let visible = match t.kind(scope) {
            BLOCK => t.children(scope).take_while(|c| *c != child).any(|c| match t.kind(c) {
                PROPERTY => t.name(c) == Some(name),
                DESTRUCTURING_DECLARATION => destructured_names(t, c).any(|n| n == name),
                _ => false,
            }),
            FUN | FUNCTION_LITERAL | PROPERTY_ACCESSOR | SECONDARY_CONSTRUCTOR | CATCH if t.kind(child) != VALUE_PARAMETER_LIST => {
                let params = t.first_child_of_kind(scope, VALUE_PARAMETER_LIST).map(|l| t.children(l).filter(|p| t.kind(*p) == VALUE_PARAMETER).collect::<Vec<_>>()).unwrap_or_default();
                if t.kind(scope) == FUNCTION_LITERAL && params.is_empty() {
                    name == "it" && t.parent(scope).is_some_and(|l| has_implicit_parameter(t, sem, l))
                } else {
                    params.into_iter().any(|p| parameter_names(t, p).any(|n| n == name))
                }
            }
            FOR if t.kind(child) == BODY => t.first_child_of_kind(scope, VALUE_PARAMETER).is_some_and(|p| parameter_names(t, p).any(|n| n == name)),
            WHEN if t.kind(child) == WHEN_ENTRY => t.first_child_of_kind(scope, PROPERTY).is_some_and(|p| t.name(p) == Some(name)),
            _ => false,
        };
        if visible {
            return true;
        }
        child = scope;
    }
    false
}

/// The names a parameter declares: its own, or its destructured entries'.
fn parameter_names<'t>(t: &'t SyntaxTree, param: NodeId) -> Box<dyn Iterator<Item = &'t str> + 't> {
    match t.first_child_of_kind(param, DESTRUCTURING_DECLARATION) {
        Some(d) => Box::new(destructured_names(t, d)),
        None => Box::new(t.name(param).into_iter()),
    }
}

fn destructured_names<'t>(t: &'t SyntaxTree, decl: NodeId) -> impl Iterator<Item = &'t str> + 't {
    t.children(decl).filter(move |e| t.kind(*e) == DESTRUCTURING_DECLARATION_ENTRY).filter_map(move |e| t.name(e))
}

/// detekt 1.23.8 `KtLambdaExpression.hasImplicitParameterReference(implicitParameter,
/// bindingContext)`: a reference `it` whose strict parent lambda is `lambda` resolves to the
/// implicit parameter (2.0 accepts any descendant).
fn has_direct_implicit_parameter_reference(t: &SyntaxTree, sem: Semantic<'_>, lambda: NodeId) -> bool {
    if !lambda_value_parameters(t, lambda).is_empty() {
        return false;
    }
    let Some(params) = t.function_literal(lambda).and_then(|f| sem.declaration(f)).map(|s| s.value_parameters()) else { return false };
    let [param] = &params[..] else { return false };
    let Some(implicit) = param.symbol else { return false };
    t.descendants(lambda).any(|d| {
        t.kind(d) == REFERENCE_EXPRESSION && t.node_text(d) == "it" && t.strict_parent_of_kinds(d, &[LAMBDA_EXPRESSION]) == Some(lambda) && sem.reference(d).is_some_and(|s| s.handle == implicit)
    })
}

fn ancestors(t: &SyntaxTree, n: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    std::iter::successors(t.parent(n), move |x| t.parent(*x))
}

/// `getParentOfType<KtClassOrObject>(strict = false)`.
fn enclosing_class_or_object(t: &SyntaxTree, n: NodeId) -> Option<NodeId> {
    std::iter::once(n).chain(ancestors(t, n)).find(|x| matches!(t.kind(*x), CLASS | OBJECT_DECLARATION | OBJECT_LITERAL | ENUM_ENTRY)).map(|x| {
        // `KtObjectLiteralExpression` is not a class; its declaration is.
        if t.kind(x) == OBJECT_LITERAL {
            t.first_child_of_kind(x, OBJECT_DECLARATION).unwrap_or(x)
        } else {
            x
        }
    })
}

/// `KtDeclaration.accessibleClasses`.
fn accessible_classes(t: &SyntaxTree, declaration: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    // The rule's own `containingClassOrObject()` (nearest enclosing class or object), then the
    // PSI `containingClassOrObject` of each inner class.
    let mut current = enclosing_class_or_object(t, declaration);
    if current.is_some_and(|c| t.kind(c) == CLASS) {
        while let Some(c) = current {
            out.push(c);
            current = if t.is_inner(c) { t.containing_class_or_object(c) } else { None };
        }
    } else {
        out.extend(std::iter::once(declaration).chain(ancestors(t, declaration)).filter(|x| t.kind(*x) == OBJECT_DECLARATION));
    }
    out
}

fn lambda_value_parameters(t: &SyntaxTree, lambda: NodeId) -> Vec<NodeId> {
    t.function_literal(lambda).map(|f| t.value_parameters(f)).unwrap_or_default()
}

/// `KtLambdaExpression.hasImplicitParameter()`.
fn has_implicit_parameter(t: &SyntaxTree, sem: Semantic<'_>, lambda: NodeId) -> bool {
    lambda_value_parameters(t, lambda).is_empty() && t.function_literal(lambda).and_then(|f| sem.declaration(f)).is_some_and(|s| s.value_parameters().len() == 1)
}

/// `KtLambdaExpression.hasImplicitParameterReference()`.
fn has_implicit_parameter_reference(t: &SyntaxTree, sem: Semantic<'_>, lambda: NodeId) -> bool {
    if !lambda_value_parameters(t, lambda).is_empty() {
        return false;
    }
    let Some(params) = t.function_literal(lambda).and_then(|f| sem.declaration(f)).map(|s| s.value_parameters()) else { return false };
    let [param] = &params[..] else { return false };
    let Some(implicit) = param.symbol else { return false };
    t.descendants(lambda).any(|d| t.kind(d) == REFERENCE_EXPRESSION && t.node_text(d) == "it" && sem.reference(d).is_some_and(|s| s.handle == implicit))
}

fn check_name_shadowing(t: &SyntaxTree, sem: Semantic<'_>, declaration: NodeId, skip_from: NodeId, found: &mut Vec<(NodeId, String)>) {
    let Some(name_id) = t.name_identifier(declaration) else { return };
    let name = t.node_text(name_id);
    if name == "_" {
        return;
    }
    let accessible = accessible_classes(t, declaration);
    let matched = ancestors(t, skip_from).any(|parent| {
        let container = enclosing_class_or_object(t, parent);
        let is_accessible = (container.is_none() && accessible.is_empty()) || container.is_some_and(|c| accessible.contains(&c));
        is_accessible
            && match t.kind(parent) {
                CLASS => {
                    let in_initializer = std::iter::once(declaration).chain(ancestors(t, declaration)).any(|x| t.kind(x) == CLASS_INITIALIZER);
                    let same_class = ancestors(t, declaration).find(|x| t.kind(*x) == CLASS) == Some(parent);
                    in_initializer && same_class && t.primary_constructor(parent).is_some_and(|pc| t.value_parameters(pc).into_iter().any(|p| t.name(p) == Some(name)))
                }
                FUN | FUNCTION_LITERAL | PRIMARY_CONSTRUCTOR | SECONDARY_CONSTRUCTOR => t.value_parameters(parent).into_iter().any(|p| t.name(p) == Some(name)),
                LAMBDA_EXPRESSION => {
                    let params = lambda_value_parameters(t, parent);
                    if params.is_empty() {
                        has_implicit_parameter(t, sem, parent) && name == "it"
                    } else {
                        params.into_iter().any(|p| t.name(p) == Some(name))
                    }
                }
                _ => false,
            }
    });
    if matched {
        found.push((name_id, format!("Name shadowed: {name}")));
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/NoNameShadowingSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_messages!(report_shadowing_variable, "", r#"fun test(i: Int) {
    val i = 1
}"#, ["Name shadowed: i"]);
    typed_messages!(report_shadowing_destructuring_declaration_entry, "", r#"fun test(j: Int) {
    val (j, _) = 1 to 2
}"#, ["Name shadowed: j"]);
    typed_messages!(report_shadowing_lambda_parameter, "", r#"fun test(k: Int) {
    listOf(1).map { k ->
    }
}"#, ["Name shadowed: k"]);
    typed_messages!(report_shadowing_nested_lambda_it_parameter, "", r#"fun test() {
    listOf(1).forEach {
        listOf(2).forEach { it ->
        }
    }
}"#, ["Name shadowed: it"]);
    typed_case!(does_not_report_when_implicit_it_parameter_isn_t_used, "", r#"fun test() {
    listOf(1).forEach {
        listOf(2).forEach {
        }
    }
}"#, 0);
    typed_case!(does_not_report_not_shadowing_variable, "", r#"fun test(i: Int) {
    val j = i
}"#, 0);
    typed_case!(does_not_report_different_name_with_file_level_prop, "", r#"val a: Int = 0
fun test(b: Int) {
}"#, 0);
    typed_case!(does_not_report_not_shadowing_nested_lambda_implicit_it_parameter, "", r#"fun test() {
    listOf(1).forEach { i ->
        listOf(2).forEach {
            println(it)
        }
    }
    "".run {
        listOf(2).forEach {
            println(it)
        }
    }
    listOf("").let { list ->
        list.map { it + "x" }
    }
}"#, 0);
    typed_case!(reports_shadowing_of_variable_in_local_function_when_param_name_is_same, "", r#"fun test(a: Int) {
    fun localTest(a: Int) {
    }
}"#, 1);
    typed_case!(does_not_report_shadowing_of_variable_in_local_function_when_param_name_is_different, "", r#"fun test(a: Int) {
    fun localTest(b: Int) {
    }
}"#, 0);
    typed_case!(reports_when_use_is_inside_a_call_of_function_7741, "", r#"fun asdf(rotation: Float, onClick: (Float) -> Unit) {
    foo {
        asdf(rotation) { rotation -> onClick(rotation) }
    }
}

fun foo(block: () -> Unit) {
}"#, 1);
    typed_case!(does_not_report_when_outer_lambda_doesn_t_have_it_ref_8069, "", r#"class MySettingsPlugin {
    fun apply(settings: Any) {
        settings.beforeProject {
            val f = listOf<String>()
            f.map { java.io.File(it) }
        }
    }

    fun Any.beforeProject(block: Any.() -> Unit) {
        this.block()
    }
}"#, 0);
    typed_case!(does_report_when_outer_lambda_does_have_it_ref_and_it_is_used, "", r#"class MySettingsPlugin {
    fun apply(settings: Any) {
        settings.beforeProject {
            val f = listOf<String>()
            f.map { java.io.File(it) }
        }
    }

    fun Any.beforeProject(block: (Any) -> Unit) {
        block(this)
    }
}"#, 1);
    typed_case!(does_not_report_when_outer_lambda_does_have_it_ref_and_it_is_not_used, "", r#"class MySettingsPlugin {
    fun apply(settings: Any) {
        settings.beforeProject {
            val f = listOf<String>()
            f.map { java.io.File("soem path") }
        }
    }

    fun Any.beforeProject(block: (Any) -> Unit) {
        block(this)
    }
}"#, 0);
    typed_messages!(does_report_when_unnamed_function_is_used, "", r#"fun test() {
    fun (a: Int) {
        fun foo(a: Int) {
            
        }
    }

    fun foo(b: Int) {
         fun (b: Int) {}   
    }
}"#, ["Name shadowed: a", "Name shadowed: b"]);
    typed_messages!(does_report_when_unnamed_function_is_used_present_inside_a_class, "", r#"class Test {
    fun test() {
    fun (a: Int) {
        fun foo(a: Int) {
            
        }
    }

    fun foo(b: Int) {
         fun (b: Int) {}   
    }
}
}"#, ["Name shadowed: a", "Name shadowed: b"]);
    typed_case!(does_not_report_when_underscore_placeholder_for_unused_variables_is_used_present_inside_a_function, "", r#"fun bar(a: Int) {
    foo { _ -> 
        val (c, _) = 1 to 2
    }        
}

fun foo(b: (Int) -> Unit) {
     return b(0)   
}"#, 0);
    typed_case!(does_not_report_when_underscore_placeholder_for_unused_variables_is_used_present_inside_a_class, "", r#"class Test {
    fun bar(a: Int) {
        foo { _ -> 
            val (c, _) = 1 to 2
        }        
    }

    fun foo(b: (Int) -> Unit) {
         return b(0)   
    }
}"#, 0);
    typed_case!(does_not_report_class_with_param_and_property, "", r#"class Foo(val a: Int, b: Int)"#, 0);
    typed_case!(does_not_report_class_and_function_has_same_param_name, "", r#"class Foo(val a: Int) {
    fun foo(a: Int) {
        // this access
    }
}"#, 0);
    typed_case!(does_not_report_class_param_without_val_var_and_function_has_same_param_name, "", r#"class Foo(a: Int) {
    fun foo(a: Int) {}
}"#, 0);
    typed_case!(does_report_class_param_without_val_var_and_function_inside_init_has_same_param_name, "", r#"class Foo(a: Int) {
    init {
        fun foo(a: Int) {}
    }
}"#, 1);
    typed_case!(does_not_report_class_and_lambda_has_same_param_name, "", r#"class Foo(val a: Int) {
    fun foo() {
        listOf(1).map { a -> }
    }
}"#, 0);
    typed_case!(does_not_report_class_param_without_val_or_var_and_lambda_has_same_param_name, "", r#"class Foo(a: Int) {
    fun foo() {
        listOf(1).map { a -> }
    }
}"#, 0);
    typed_messages!(does_report_class_param_without_val_or_var_and_lambda_inside_init_has_same_param_name, "", r#"class Foo(a: Int, b: Int) {
    init {
        fun foo() {
            listOf(1).map { a -> }
        }
        listOf(1).map { b -> }
    }
}"#, ["Name shadowed: a", "Name shadowed: b"]);
    typed_case!(does_not_report_when_same_name_is_used_in_companion_class_and_class, "", r#"class Foo(val a: Int) {
    companion object {
        fun foo() {
            listOf(1).map { a -> }
        }
        fun bar(a: Int) {}
        init {
            listOf(1).map { a -> }
        }
    }
}"#, 0);
    typed_case!(does_not_report_when_same_name_used_in_object_and_class, "", r#"class Foo(val a: Int) {
    object A {
        fun foo() {
            listOf(1).map { a -> }
        }
        fun bar(a: Int) {}
        init {
            listOf(1).map { a -> }
            fun foo() {
                listOf(1).map { a -> }
            }
        }
    }
}"#, 0);
    typed_case!(does_not_report_when_different_name_used_in_object_and_nested_object, "", r#"object A {
    val a: Int = 0
    object B {
        val b : Int = 0
    }
}"#, 0);
    typed_case!(does_not_report_when_same_name_used_in_object_and_nested_object, "", r#"object A {
    val a: Int = 0
    object B {
        // A.a access
        val a : Int = 0
    }
}"#, 0);
    typed_case!(does_not_report_when_different_name_used_in_object_and_nested_object_with_class, "", r#"class Abc(val a: Int, val b: Int) {
    object A {
        val a: Int = 0
        object B {
            val b : Int = 0
        }
    }
}"#, 0);
    typed_case!(report_shadowing_variable_with_instance_level_prop, "", r#"class A {
    val i: Int = 0
    fun test(i: Int) {
        // this access
    }
}"#, 0);
    typed_case!(does_not_report_shadowing_variable_with_instance_level_extension_prop, "", r#"class A {
    val Int.i: Int
        get() = this
    fun test(i: Int) {
    }
}"#, 0);
    typed_case!(does_not_report_param_from_non_inner_class, "", r#"class A(val a: Int, val b: Int, c: Int){
    class B(val a: Int = 0) {
        fun test(b: Int) {
            listOf(1).map { c ->  }
        }
    }
}"#, 0);
    typed_case!(does_not_report_param_from_inner_class_separated_by_non_inner_class, "", r#"class A(val a: Int, val b: Int, c: Int) {
    class B {
        inner class C(val a: Int = 0) {
            fun test(b: Int) {
                listOf(1).map { c -> }
            }
        }
    }
}"#, 0);
    typed_case!(does_not_report_param_from_inner_class, "", r#"class A(val a: Int, val b: Int, val c: Int, val d: Int){
    inner class B(val a: Int = 0) {
        fun test(b: Int) {
            // this access
            listOf(1).map { c ->  }
        }
        init {
            listOf(1).map { d ->  }
        }
    }
}"#, 0);
    typed_case!(does_not_report_param_from_inner_class_when_class_doesn_t_use_var_or_val, "", r#"class A(a: Int, b: Int, c: Int, d: Int, e: Int) {
    inner class B(val a: Int = 0) {
        fun test(b: Int) {
            listOf(1).map { c ->  }
        }
        init {
            listOf(1).map { d -> print(d) }
        }
        val e: Int = 0
    }
}"#, 0);
    typed_case!(does_not_report_param_from_nested_inner_class, "", r#"class A(val a: Int, val b: Int, val c: Int, val d: Int){
    inner class B {
        // this access
        inner class C(val a: Int = 0) {
            fun test(b: Int) {
                listOf(1).map { c ->  }
            }
        }
        init {
            listOf(1).map { d ->  }
        }
    }
}"#, 0);
    typed_case!(does_not_report_class_inside_function_with_different_names, "", r#"fun foo(a: Int, b: Int, c: Int, d: Int) {
    class A(val a1: Int) {
        fun bar(b1: Int) {
            listOf(1).map { c1 -> }
        }

        init {
            listOf(1).map { d1 -> }
        }
    }
}"#, 0);
    typed_case!(does_not_report_when_anonymous_object_is_used, "", r#"fun test() {
    object {
        val a: Int = 0
        init {
            listOf<Int>().map { a ->
                // this access
            }
        }
    }
}"#, 0);

    /// `(line, column)` of the findings of the detekt 1.23.8 rule (detekt 1.x task).
    fn starts_1x(code: &str) -> Option<Vec<(u32, u32)>> {
        let issues = crate::rules::detekt::test_util::lint_typed_1x(super::provider(), "", code)?;
        Some(crate::rules::detekt::test_util::starts(&issues))
    }

    /// Positions detekt-cli 1.23.8 reports on this file (Kotlin 2.0.21 stdlib, `--jvm-target 17`):
    /// K1's NAME_SHADOWING is reported on local variables (also in nested blocks, local
    /// functions and local or anonymous classes, loop and `when` subject variables) and lambda
    /// parameters that shadow an earlier local variable or parameter, not on the parameters of
    /// functions, anonymous functions or catch clauses nor on destructured lambda parameters.
    #[test]
    fn detekt1_reports_what_k1_name_shadowing_reports() {
        let code = r#"fun outer(body: Int, optional: String?, value: List<Int>) {
    fun local(body: String) = body.length
    optional?.let { optional -> println(optional) }
    value.forEach { value -> println(value) }
    listOf(1 to 2).map { (body, x) -> body + x }
    val a = 1
    run {
        val a = 2
        println(a)
    }
    if (body > 0) {
        val body = 3
        println(body)
    }
    val optional = "x"
    println(local("") + a + optional.length)
    listOf(1).forEach {
        listOf(2).forEach { x -> println(it + x) }
    }
    listOf(1).forEach {
        val it = 5
        println(it)
    }
}

class C(val p: Int) {
    init {
        val p = 2
        println(p)
    }
}

fun f1(a: Int, b: List<Int>, c: Int, d: Pair<Int, Int>) {
    for (a in b) println(a)
    try {
        println(c)
    } catch (c: Exception) {
        println(c)
    }
    val (x, y) = d
    run {
        val (x, z) = d
        println(x + z)
    }
    fun local() {
        val y = 5
        println(y)
    }
    val o = object {
        fun m() {
            val x = 3
            println(x)
        }
    }
    class Local {
        fun n(y: Int) = y
    }
    when (val c = a + 1) {
        1 -> println(c)
    }
    println(x + y + o.hashCode() + Local().n(1))
    b.forEach { _ -> println() }
    val g = { d: Int -> d }
    val h = fun(c: Int) = c
    println(g(1) + h(2))
    listOf(1).forEach {
        listOf(2).map { it -> it }
    }
}
"#;
        let Some(starts) = starts_1x(code) else { return };
        assert_eq!(starts, [(3, 21), (4, 21), (8, 13), (12, 13), (15, 9), (21, 13), (34, 10), (42, 14), (46, 13), (51, 17), (58, 15), (63, 15), (67, 25)]);
    }

    /// detekt 1.23.8 reports a lambda whose own body refers to its implicit `it` inside a
    /// lambda with an implicit parameter; a reference from a nested lambda does not count (the
    /// 2.0 rule counts it).
    #[test]
    fn detekt1_implicit_it_counts_only_direct_references() {
        let code = r#"fun f() {
    listOf(1).forEach {
        listOf(2).forEach { println(it) }
    }
    listOf(1).forEach {
        listOf(2).forEach {
            listOf(3).map { x -> x + it }
        }
    }
}
"#;
        let Some(starts) = starts_1x(code) else { return };
        assert_eq!(starts, [(3, 27)]);
        let issues = crate::rules::detekt::test_util::lint_typed(super::provider(), "", code).unwrap();
        assert_eq!(crate::rules::detekt::test_util::starts(&issues), [(3, 27), (6, 27)]);
    }
}

