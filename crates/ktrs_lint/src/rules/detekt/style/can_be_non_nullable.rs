//! Port of detekt CanBeNonNullable (detekt contributors, Apache-2.0), v2.0.0-alpha.6.
//! Modified: translated to Rust.
//!
//! Two independent passes over the file, like detekt's two visitors:
//! - properties declared nullable that are never given a nullable value (initializer, getter,
//!   delegate, assignments in this file) and cannot be set from outside;
//! - nullable parameters of non-override functions that are forced non-null (`!!`,
//!   `requireNotNull`, `checkNotNull`), guarded by a leading `if (p == null) return`, or only
//!   checked for non-null by a function consisting of that single check.
use crate::psi::{is_expression, Psi};
use crate::rule::FileContext;
use crate::rules::detekt::typed_util::is_nullable_expression;
use ktrs_semantic::{CallKind, Semantic, SymbolHandle, TypeKind};
use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};
use std::collections::HashMap;

crate::simple_typed_rule!(
    CanBeNonNullable,
    "CanBeNonNullable",
    "style",
    "Variable can be changed to non-nullable, as it is never set to null.",
    false,
    |ctx, sem, _meta| {
        check_properties(ctx, sem);
        check_parameters(ctx, sem);
    }
);

/// `singleVariableAccessCall()?.symbol`.
fn variable(sem: Semantic<'_>, n: NodeId) -> Option<SymbolHandle> {
    sem.call(n).filter(|c| c.kind() == CallKind::VariableAccess).map(|c| c.symbol().handle)
}

// ---------------------------------------------------------------------------- properties

fn check_properties(ctx: &mut FileContext<'_>, sem: Semantic<'_>) {
    let t = ctx.tree;
    let mut candidates: HashMap<SymbolHandle, NodeId> = HashMap::new();
    for &p in ctx.nodes(PROPERTY) {
        // Locals have no FqName, so admit them explicitly.
        if (t.is_local(p) || has_fq_name(t, p)) && is_candidate(t, sem, p) {
            if let Some(symbol) = sem.declaration(p) {
                candidates.insert(symbol.handle, p);
            }
        }
    }
    for &e in ctx.nodes(BINARY_EXPRESSION) {
        if t.operation_token(e) != Some(EQ) {
            continue;
        }
        let Some(assigned) = t.binary_left(e).and_then(|l| variable(sem, l)) else { continue };
        if candidates.contains_key(&assigned) && t.binary_right(e).is_some_and(|r| is_nullable_type(t, sem, r)) {
            // Assigned a nullable value, so it can't be made non-nullable.
            candidates.remove(&assigned);
        }
    }
    let mut remaining: Vec<NodeId> = candidates.into_values().collect();
    remaining.sort();
    for p in remaining {
        ctx.report(p, format!("The nullable variable '{}' can be made non-nullable.", t.name(p).unwrap_or("")));
    }
}

/// `KtProperty.fqName != null`: a non-local property whose containers are all named
/// (no local class or object literal on the way to the file).
fn has_fq_name(t: &SyntaxTree, p: NodeId) -> bool {
    t.ancestors(p).all(|a| matches!(t.kind(a), CLASS_BODY | CLASS | OBJECT_DECLARATION | ENUM_ENTRY | KT_FILE))
}

fn is_candidate(t: &SyntaxTree, sem: Semantic<'_>, p: NodeId) -> bool {
    // `containingClass()` is the nearest `KtClass` (objects are skipped) and crosses function
    // boundaries, hence the `isLocal` check first.
    let excluded_member = t.is_open(p) || t.is_abstract(p) || t.ancestors(p).find(|&a| matches!(t.kind(a), CLASS | ENUM_ENTRY)).is_some_and(|c| t.is_interface(c));
    if !t.is_local(p) && excluded_member {
        return false;
    }
    let Some(type_ref) = t.type_reference(p) else { return false };
    if !sem.type_reference(type_ref).is_some_and(|ty| ty.is_marked_nullable()) {
        return false;
    }
    let set_to_non_nullable = !t.initializer(p).is_some_and(|i| is_nullable_type(t, sem, i))
        && !t.property_accessor(p, true).is_some_and(|g| accessor_returns_nullable(t, sem, g))
        && !t.property_delegate(p).is_some_and(|d| delegate_returns_nullable(sem, d));
    let cannot_set_via_non_private_means =
        t.is_local(p) || !t.is_var(p) || t.is_private(p) || t.property_accessor(p, false).is_some_and(|s| t.is_private(s));
    set_to_non_nullable && cannot_set_via_non_private_means
}

/// `KtPropertyDelegate.returnsNullable()`: the declared return type of the resolved `getValue`
/// operator (a type parameter counts by its bounds); nullable when it does not resolve.
fn delegate_returns_nullable(sem: Semantic<'_>, delegate: NodeId) -> bool {
    let get_value = sem.property_delegate_calls(delegate).into_iter().find(|c| c.symbol().info().name == "getValue");
    let Some(ty) = get_value.and_then(|c| c.symbol().return_type()) else { return true };
    if matches!(ty.kind(), TypeKind::TypeParameter { .. }) {
        ty.can_be_null()
    } else {
        ty.is_marked_nullable()
    }
}

/// `isNullableType()` of a getter: its expression body, else any returned expression.
fn accessor_returns_nullable(t: &SyntaxTree, sem: Semantic<'_>, accessor: NodeId) -> bool {
    if let Some(initializer) = t.initializer(accessor) {
        return is_nullable_expression(t, sem, initializer, true);
    }
    t.body_expression(accessor).is_some_and(|body| {
        t.descendants(body).filter(|&n| t.kind(n) == RETURN).any(|r| t.returned_expression(r).is_none_or(|e| is_nullable_type(t, sem, e)))
    })
}

/// `isNullableType()` of an expression: a value of type parameter type `T` is not nullable
/// (the property could be declared `T`), otherwise `isNullable(true)`.
fn is_nullable_type(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId) -> bool {
    match sem.expression_type(e) {
        Some(ty) if matches!(ty.kind(), TypeKind::TypeParameter { .. }) => ty.is_marked_nullable(),
        _ => is_nullable_expression(t, sem, e, true),
    }
}

// ---------------------------------------------------------------------------- parameters

/// What the function body does with a nullable parameter.
struct NullableParam {
    node: NodeId,
    is_null_checked: bool,
    is_non_null_checked: bool,
    is_non_null_forced: bool,
    is_null_check_returns_unit: bool,
}

type Params = HashMap<SymbolHandle, NullableParam>;

fn check_parameters(ctx: &mut FileContext<'_>, sem: Semantic<'_>) {
    let t = ctx.tree;
    for &function in ctx.nodes(FUN) {
        // An override (and everything inside it) is never visited.
        if t.is_override(function) || t.ancestors(function).any(|n| t.kind(n) == FUN && t.is_override(n)) {
            continue;
        }
        let mut params = Params::new();
        for p in t.value_parameters(function) {
            let nullable_type_element = t.type_reference(p).and_then(|r| t.children(r).find(|&c| is_type_element(t.kind(c)))).is_some_and(|e| t.kind(e) == NULLABLE_TYPE);
            if nullable_type_element {
                if let Some(s) = sem.declaration(p) {
                    params.insert(s.handle, NullableParam { node: p, is_null_checked: false, is_non_null_checked: false, is_non_null_forced: false, is_null_check_returns_unit: false });
                }
            }
        }
        if params.is_empty() {
            continue;
        }
        let valid_single_child_expression = t.body_block_expression(function).is_some_and(|b| {
            let statements = t.block_statements(b);
            statements.len() == 1 && !matches!(t.kind(statements[0]), RETURN | DOT_QUALIFIED_EXPRESSION | CALL_EXPRESSION)
        });
        for c in t.children(function) {
            visit(t, sem, c, &mut params);
        }
        let mut found: Vec<NullableParam> = params.into_values().collect();
        found.sort_by_key(|p| p.node);
        for p in found {
            let only_non_null_check = valid_single_child_expression && p.is_non_null_checked && !p.is_null_checked;
            if p.is_non_null_forced || p.is_null_check_returns_unit || only_non_null_check {
                ctx.report(p.node, format!("The nullable parameter '{}' can be made non-nullable.", t.name(p.node).unwrap_or("")));
            }
        }
    }
}

fn is_type_element(k: SyntaxKind) -> bool {
    matches!(k, NULLABLE_TYPE | USER_TYPE | FUNCTION_TYPE | DYNAMIC_TYPE | INTERSECTION_TYPE)
}

fn update(sem: Semantic<'_>, e: NodeId, params: &mut Params, f: impl FnOnce(&mut NullableParam)) {
    if let Some(p) = variable(sem, e).and_then(|s| params.get_mut(&s)) {
        f(p);
    }
}

/// `getRootExpression()`: the receiver at the start of a qualified chain.
fn root(t: &SyntaxTree, mut e: NodeId) -> NodeId {
    while matches!(t.kind(e), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION) {
        let Some(r) = t.receiver_expression(e) else { break };
        e = r;
    }
    e
}

fn is_valid_else_expression(t: &SyntaxTree, e: Option<NodeId>) -> bool {
    e.is_some_and(|n| !matches!(t.kind(n), IF | WHEN))
}

/// `getDescriptor(left, right)`: the variable of the first operand that is a name reference.
fn descriptor(t: &SyntaxTree, sem: Semantic<'_>, left: Option<NodeId>, right: Option<NodeId>) -> Option<SymbolHandle> {
    [left, right].into_iter().flatten().find(|&n| t.kind(n) == REFERENCE_EXPRESSION).and_then(|n| variable(sem, n))
}

/// `isNullableCheck(typeReference, isNegated)`.
fn is_nullable_check(t: &SyntaxTree, sem: Semantic<'_>, holder: NodeId) -> bool {
    let Some(type_ref) = t.first_child_of_kind(holder, TYPE_REFERENCE) else { return false };
    let nullable = sem.type_reference(type_ref).is_some_and(|ty| ty.is_marked_nullable());
    let negated = match t.kind(holder) {
        IS_EXPRESSION => t.operation_token(holder) == Some(NOT_IS),
        _ => t.first_child_of_kind(holder, NOT_IS).is_some(),
    };
    nullable != negated
}

/// `getNonNullChecks(parentOperatorToken)`: the parameters checked for being non-null.
fn non_null_checks(t: &SyntaxTree, sem: Semantic<'_>, e: Option<NodeId>, parent: Option<SyntaxKind>, params: &mut Params) -> Vec<SymbolHandle> {
    let Some(e) = e else { return Vec::new() };
    let mut out = Vec::new();
    match t.kind(e) {
        BINARY_EXPRESSION => {
            let left = t.binary_left(e).map(|n| t.deparenthesize(n));
            let right = t.binary_right(e).map(|n| t.deparenthesize(n));
            if t.is_null_check(e, true) {
                if let Some(p) = descriptor(t, sem, left, right).and_then(|s| params.get_mut(&s)) {
                    p.is_null_checked = true;
                }
            } else if t.is_null_check(e, false) && parent != Some(OROR) {
                out.extend(descriptor(t, sem, left, right));
            }
            let op = t.operation_token(e);
            out.extend(non_null_checks(t, sem, left, op, params));
            out.extend(non_null_checks(t, sem, right, op, params));
        }
        IS_EXPRESSION => {
            let Some(symbol) = t.first_expression_child(e).and_then(|n| variable(sem, n)) else { return out };
            if is_nullable_check(t, sem, e) {
                if let Some(p) = params.get_mut(&symbol) {
                    p.is_null_checked = true;
                }
            } else {
                out.push(symbol);
            }
        }
        _ => {}
    }
    out
}

/// `evaluateCheckStatement(elseExpression)`.
fn evaluate_check_statement(t: &SyntaxTree, sem: Semantic<'_>, e: Option<NodeId>, else_expression: Option<NodeId>, params: &mut Params) {
    let with_else = is_valid_else_expression(t, else_expression);
    for s in non_null_checks(t, sem, e, None, params) {
        if let Some(p) = params.get_mut(&s) {
            p.is_non_null_checked = true;
            if with_else {
                p.is_null_checked = true;
            }
        }
    }
}

/// `KtExpression.isFirstStatement()`.
fn is_first_statement(t: &SyntaxTree, e: NodeId) -> bool {
    t.parent(e).filter(|&b| t.kind(b) == BLOCK).is_some_and(|b| t.block_statements(b).first() == Some(&e))
}

fn visit(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId, params: &mut Params) {
    match t.kind(e) {
        FUN if t.is_override(e) => return,
        CALL_EXPRESSION => {
            let callee = sem.call(e).filter(|c| c.kind() == CallKind::Function).map(|c| c.symbol().info().name);
            if matches!(callee.as_deref(), Some("requireNotNull" | "checkNotNull")) {
                for a in t.value_arguments(e) {
                    if let Some(a) = t.argument_expression(a) {
                        update(sem, a, params, |p| p.is_non_null_forced = true);
                    }
                }
            }
        }
        POSTFIX_EXPRESSION if t.operation_token(e) == Some(EXCLEXCL) => {
            if let Some(base) = t.unary_base(e) {
                update(sem, base, params, |p| p.is_non_null_forced = true);
            }
        }
        SAFE_ACCESS_EXPRESSION => {
            if let Some(r) = t.receiver_expression(e) {
                update(sem, r, params, |p| p.is_non_null_checked = true);
            }
        }
        DOT_QUALIFIED_EXPRESSION => {
            // Only a function whose extension receiver is not nullable rules out null receivers.
            let is_extension_for_nullable = match sem.call(e).filter(|c| c.kind() == CallKind::Function) {
                Some(c) => c.symbol().receiver_type().is_none_or(|ty| ty.is_marked_nullable()),
                None => true,
            };
            if is_extension_for_nullable {
                if let Some(r) = t.receiver_expression(e) {
                    update(sem, root(t, r), params, |p| p.is_null_checked = true);
                }
            }
        }
        BINARY_EXPRESSION if t.operation_token(e) == Some(ELVIS) => {
            if let Some(left) = t.binary_left(e) {
                update(sem, root(t, left), params, |p| p.is_null_checked = true);
            }
        }
        IF => {
            let condition = t.if_condition(e);
            evaluate_check_statement(t, sem, condition, t.if_else(e), params);
            if is_first_statement(t, e) {
                evaluate_null_check_returns_unit(t, sem, condition, t.if_then(e), params);
            }
        }
        WHEN => visit_when(t, sem, e, params),
        _ => {}
    }
    for c in t.children(e) {
        visit(t, sem, c, params);
    }
}

/// `evaluateNullCheckReturnsUnit`: `if (p == null) return` (or `{ return }`).
fn evaluate_null_check_returns_unit(t: &SyntaxTree, sem: Semantic<'_>, condition: Option<NodeId>, then: Option<NodeId>, params: &mut Params) {
    let then = then.and_then(|b| if t.kind(b) == BLOCK { t.block_statements(b).first().copied() } else { Some(b) });
    if !then.is_some_and(|r| t.kind(r) == RETURN && t.returned_expression(r).is_none()) {
        return;
    }
    let Some(c) = condition.filter(|&c| t.kind(c) == BINARY_EXPRESSION && t.is_null_check(c, true)) else { return };
    if let Some(p) = descriptor(t, sem, t.binary_left(c), t.binary_right(c)).and_then(|s| params.get_mut(&s)) {
        p.is_null_check_returns_unit = true;
    }
}

fn visit_when(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId, params: &mut Params) {
    // `subjectExpression` (a subject variable stands for its initializer).
    let subject = t.children(e).take_while(|&c| t.kind(c) != LBRACE).find(|&c| is_expression(t.kind(c)) || t.kind(c) == PROPERTY);
    let subject = subject.map(|s| if t.kind(s) == PROPERTY { t.initializer(s) } else { Some(s) }).flatten();
    let subject_symbols: Vec<SymbolHandle> = subject
        .into_iter()
        .flat_map(|s| std::iter::once(s).chain(t.descendants(s)))
        .filter(|&r| t.kind(r) == REFERENCE_EXPRESSION)
        .filter_map(|r| variable(sem, r))
        .filter(|&s| sem.symbol(s).return_type().is_none_or(|ty| ty.is_marked_nullable()))
        .collect();
    let entries: Vec<NodeId> = t.children(e).filter(|&n| t.kind(n) == WHEN_ENTRY).collect();
    let else_expression = entries.iter().find(|&&n| t.first_child_of_kind(n, ELSE_KEYWORD).is_some()).and_then(|&n| t.first_expression_child(n));
    let conditions: Vec<NodeId> = entries
        .iter()
        .flat_map(|&n| t.children(n).filter(|&c| matches!(t.kind(c), WHEN_CONDITION_EXPRESSION | WHEN_CONDITION_IS_PATTERN | WHEN_CONDITION_IN_RANGE)))
        .collect();
    if subject_symbols.is_empty() {
        for c in conditions {
            if t.kind(c) == WHEN_CONDITION_EXPRESSION {
                evaluate_check_statement(t, sem, t.first_expression_child(c), else_expression, params);
            }
        }
        return;
    }
    // `evaluateSubjectWhenExpression`.
    let (mut null_checked, mut non_null_checked) = (false, false);
    for c in conditions {
        match t.kind(c) {
            WHEN_CONDITION_EXPRESSION if t.first_expression_child(c).is_some_and(|x| t.node_text(x) == "null") => null_checked = true,
            WHEN_CONDITION_IS_PATTERN => {
                if is_nullable_check(t, sem, c) {
                    null_checked = true;
                } else {
                    non_null_checked = true;
                }
            }
            _ => {}
        }
    }
    if is_valid_else_expression(t, else_expression) {
        if null_checked {
            non_null_checked = true;
        } else if non_null_checked {
            null_checked = true;
        }
    }
    for s in subject_symbols {
        if let Some(p) = params.get_mut(&s) {
            p.is_null_checked |= null_checked;
            p.is_non_null_checked |= non_null_checked;
        }
    }
}
#[cfg(test)]
mod tests {
    crate::typed_case!(reports_when_class_level_vars_are_never_assigned_nullable_values, "", r##"
class A(bVal: Int) {
    private var a: Int? = 5
    private var b: Int?

    init {
        b = bVal
    }

    fun foo(): Int {
        val b = a!!
        a = b + 1
        val a = null
        return b
    }
}
"##, 2);
    crate::typed_case!(reports_when_class_level_vars_are_never_assigned_nullable_values_via_chained_call, "", r##"
class A {
/**
* Helper function which take non null receiver of type [M] and returns nullable type [M]
*/
fun <M : Any> M.nullable(): M? = if (System.currentTimeMillis() % 2 == 0L) this else null

/**
* Helper function which takes nullable receiver of type [M] and return non null [M]
*/
inline fun <reified M : Any> M?.nonNullable(): M 
    = this ?: M::class.java.getConstructor().newInstance()
class RandomBar {
    val nonNullId
        get() = System.currentTimeMillis().toString()
    val nullId
        get() = if (System.currentTimeMillis() % 2 == 0L) System.currentTimeMillis().toString() else null
}

    private var bar: RandomBar = RandomBar()
    private var a: String? = ""
    private var b: String? = ""
    private var c: String? = ""

    fun foo() {
        a = bar.nonNullId
        b = bar.nonNullId.nullable().nonNullable()
        c = bar.nullId.nonNullable()
    }
}
"##, 3);
    crate::typed_case!(reports_when_vars_utilize_non_nullable_delegate_values, "", r##"
import kotlin.reflect.KProperty

class A {
    private var a: Int? by PropDelegate()

    fun foo(): Int {
        val b = a!!
        a = b + 1
        val a = null
        return b
    }
}

class PropDelegate(private var propVal: Int = 0) {
    operator fun getValue(thisRef: A, property: KProperty<*>): Int {
        return propVal
    }

    operator fun setValue(thisRef: A, property: KProperty<*>, value: Any?) {
        if (value is Int) {
            propVal = value
        }
    }
}
"##, 2);
    crate::typed_case!(reports_when_nullable_val_utilize_non_nullable_delegate_values_with_any_upper_bounded, "", r##"
import kotlin.reflect.KProperty

class A {
    private val a: Int? by PropDelegate(0)
}

class PropDelegate<T: Any>(private var propVal: T) {
    operator fun getValue(thisRef: A, property: KProperty<*>): T {
        return propVal
    }
}
"##, 1);
    crate::typed_case!(does_not_report_when_non_nullable_val_utilize_non_nullable_delegate_values_with_any_upper_bounded, "", r##"
import kotlin.reflect.KProperty

class A {
    private val a: Int by PropDelegate(0)
}

class PropDelegate<T: Any>(private var propVal: T) {
    operator fun getValue(thisRef: A, property: KProperty<*>): T {
        return propVal
    }
}
"##, 0);
    crate::typed_case!(does_report_when_non_nullable_val_utilize_non_nullable_delegate_values_with_extra_nullable_type_parameter_at_the_end, "", r##"
import kotlin.reflect.KProperty

class A {
    private val a: Int? by PropDelegate<Int, String?>(0)
}

class PropDelegate<K: Any, T: Any?>(private var propVal: K) {
    operator fun getValue(thisRef: A, property: KProperty<*>): K {
        return propVal
    }
}
"##, 1);
    crate::typed_case!(does_report_when_non_nullable_val_utilize_non_nullable_delegate_values_with_extra_nullable_type_parameter_at_the_end_used_via_a_function, "", r##"
import kotlin.reflect.KProperty

class A {
    private val a: Int? by propDelegate<Int, String?>(0)

    fun <K: Any, T: Any?>propDelegate(propVal: K) = PropDelegate<K, T>(propVal)
}

class PropDelegate<K: Any, T: Any?>(private var propVal: K) {
    operator fun getValue(thisRef: A, property: KProperty<*>): K {
        return propVal
    }

    operator fun setValue(thisRef: A, property: KProperty<*>, value: K) {
        if (value is Int) {
            propVal = value
        }
    }
}
"##, 1);
    crate::typed_case!(does_report_when_non_nullable_val_utilize_non_nullable_delegate_values_with_extra_nullable_type_parameter_at_the_start, "", r##"
import kotlin.reflect.KProperty

class A {
    private val a: Int? by PropDelegate<Int?, String>(0)
}

class PropDelegate<K: Any?, T: Any>(private var propVal: K) {
    operator fun getValue(thisRef: A, property: KProperty<*>): K {
        return propVal
    }
}
"##, 0);
    crate::typed_case!(does_report_when_non_nullable_val_utilize_non_nullable_delegate_values_with_extra_nullable_type_parameter_at_the_start_via_a_function, "", r##"
import kotlin.reflect.KProperty

class A {
    private val a: Int? by PropDelegate<Int?, String>(0)

    fun <K: Any?, T: Any>propDelegate(propVal: K) = PropDelegate<K, T>(propVal)
}

class PropDelegate<K: Any?, T: Any>(private var propVal: K) {
    operator fun getValue(thisRef: A, property: KProperty<*>): K {
        return propVal
    }
}
"##, 0);
    crate::typed_case!(reports_when_file_level_vars_are_never_assigned_nullable_values, "", r##"
private var fileA: Int? = 5
private var fileB: Int? = 5

fun fileFoo() {
    fileB = 6
}
"##, 2);
    crate::typed_starts!(reports_when_class_level_name_shadowed_vars_are_never_assigned_nullable_values, "", r##"
class A {
    fun baz() {
        val r = object: Runnable {
            var g: Int? = null
            override fun run() { g = null }
        }
    }
    private var g: Int? = 0 // never assigned
}

class B {
    fun baz() {
        var g: Int? = null
        g = null
    }
    private var g: Int? = 0 // never assigned
}
"##, [(8, 5), (16, 5)]);
    crate::typed_case!(does_not_report_when_class_level_vars_are_assigned_nullable_values, "", r##"
import kotlin.random.Random

class A(fVal: Int?) {
    private var a: Int? = 0
    private var b: Int? = 0
    private var c: Int? = 0
    private var d: Int? = 0
    private var e: Int? = null
    private var f: Int?

    init {
        f = fVal
    }

    fun foo(fizz: Int): Int {
        a = null
        b = if (fizz % 2 == 0) fizz else null
        c = buzz(fizz)
        d = a
        return fizz
    }

    private fun buzz(bizz: Int): Int? {
        return if (bizz % 2 == 0) null else bizz
    }
}
class B {
    fun baz() {
        g = null
    }
    private var g: Int? = 0
}
class C {
    fun baz(a: Int?) {
        g = a
    }
    private var g: Int? = 0
}
class D {
    fun baz(a: Int?) {
        g = a?.also { println("assigning baz a to g") }
        if (a != null) println(1) else println(2)
    }
    private var g: Int? = 0
}
"##, 0);
    crate::typed_case_ignored!("disabled upstream (detekt fails it as well): Should pass, but compiler behaviour changed in Kotlin 2.3.0", does_report_when_class_level_var_is_not_assigned_to_nullable_value_in_if_and_else, "", r##"
class A {
    private var a: Int? = 0
    fun foo(fizz: Int) {
        // `if` expression is nullable in Kotlin 2.3.0 causing test to fail
        a = if (fizz % 2 == 0) fizz else 1
    }
}
"##, 1);
    crate::typed_case!(does_not_report_when_class_level_vars_are_assigned_nullable_values_via_chained_call, "", r##"
/**
* Helper function which take non null receiver of type [M] and returns nullable type [M]
*/
fun <M : Any> M.nullable(): M? = if (System.currentTimeMillis() % 2 == 0L) this else null

/**
* Helper function which takes nullable receiver of type [M] and return non null [M]
*/
inline fun <reified M : Any> M?.nonNullable(): M 
    = this ?: M::class.java.getConstructor().newInstance()
class RandomBar {
    val nonNullId
        get() = System.currentTimeMillis().toString()
    val nullId
        get() = if (System.currentTimeMillis() % 2 == 0L) System.currentTimeMillis().toString() else null
}


class A {
    private var a: String? = ""
    private var b: String? = ""
    private var c: String? = ""
    private val bar: RandomBar = RandomBar()

    fun foo() {
        a = bar.nullId
        b = bar.nullId.nonNullable().nullable()
        c = bar.nonNullId.nullable()
    }
}
"##, 0);
    crate::typed_case!(does_not_report_vars_that_utilize_nullable_delegate_values, "", r##"
class A(private var aDelegate: Int?) {
    private var a: Int? by this::aDelegate
}
"##, 0);
    crate::typed_case_ignored!("disabled upstream (detekt fails it as well): No way to get the type of the delegation body, https://youtrack.jetbrains.com/issue/KT-66039", does_report_vars_that_utilize_non_delegate_values_with_nullable_type, "", r##"
class A(private var aDelegate: Int) {
    private val a: Int? by this::aDelegate
}
"##, 1);
    crate::typed_case!(does_not_report_when_file_level_vars_are_assigned_nullable_values, "", r##"
import kotlin.random.Random

private var fileA: Int? = 5
private var fileB: Int? = null
private var fileC: Int? = 5

fun fileFoo() {
    fileC = null
}

class A {
    fun foo() {
        fileA = null
    }
}
"##, 0);
    crate::typed_case!(reports_when_vars_with_private_setters_are_never_assigned_nullable_values, "", r##"
class A {
    var a: Int? = 5
        private set
    fun foo() {
        a = 6
    }
}
"##, 1);
    crate::typed_case!(does_not_report_when_vars_with_private_setters_are_assigned_nullable_values, "", r##"
class A {
    var a: Int? = 5
        private set
    fun foo() {
        a = null
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_vars_use_public_setters, "", r##"
class A {
    var a: Int? = 5
    fun foo() {
        a = 6
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_vars_use_non_private_setters, "", r##"
class A {
    var a: Int? = 5
        internal set
    fun foo() {
        a = 6
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_private_vars_are_declared_in_the_constructor, "", r##"
class A(private var a: Int?) {
    fun foo() {
        a = 6
    }
}
"##, 0);
    crate::typed_case!(reports_when_class_level_vals_are_set_to_non_nullable_values, "", r##"
class A(cVal: Int) {
    val a: Int? = 5
    val b: Int?
    val c: Int?

    init {
        b = 5
        c = cVal
    }
}
"##, 3);
    crate::typed_case_ignored!("disabled upstream (detekt fails it as well): No way to get the type of the delegation body, https://youtrack.jetbrains.com/issue/KT-66039", reports_when_vals_utilize_non_nullable_delegate_values, "", r##"
class A {
    val a: Int? by lazy {
        5
    }
}
"##, 1);
    crate::typed_case_ignored!("disabled upstream (detekt fails it as well): No way to get the type of the delegation body, https://youtrack.jetbrains.com/issue/KT-66039", reports_when_vals_utilize_non_nullable_delegate_using_callable_ref, "", r##"
class A {
    fun getVal() = 5
    val a: Int? by lazy(::getVal)
}
"##, 1);
    crate::typed_case!(does_not_report_when_vals_utilize_nullable_delegate_using_callable_ref, "", r##"
class A {
    fun getVal() = if (System.currentTimeMillis() % 2 == 0L) 5 else null
    val a: Int? by lazy(::getVal)
}
"##, 0);
    crate::typed_case_ignored!("disabled upstream (detekt fails it as well): No way to get the type of the delegation body, https://youtrack.jetbrains.com/issue/KT-66039", does_report_when_vals_utilize_non_nullable_delegate_values_using_observable, "", r##"
import kotlin.properties.Delegates
class A {
    val a: Int? by Delegates.observable(0, { _, _, _ -> })
}
"##, 1);
    crate::typed_case!(does_not_report_when_vals_utilize_nullable_delegate_values_using_observable, "", r##"
import kotlin.properties.Delegates
class A(initialVal: Int?) {
    val a: Int? by Delegates.observable(initialVal, { _, _, _ -> })
}
"##, 0);
    crate::typed_case!(reports_when_file_level_vals_are_set_to_non_nullable_values, "", r##"
val fileA: Int? = 5
"##, 1);
    crate::typed_case!(does_not_report_when_class_level_vals_are_assigned_a_nullable_value, "", r##"
class A(cVal: Int?) {
    val a: Int? = null
    val b: Int?
    val c: Int?

    init {
        b = null
        c = cVal
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_class_level_vals_are_assigned_a_nullable_value_by_chained_call, "", r##"
/**
* Helper function which take non null receiver of type [M] and returns nullable type [M]
*/
fun <M : Any> M.nullable(): M? = if (System.currentTimeMillis() % 2 == 0L) this else null

/**
* Helper function which takes nullable receiver of type [M] and return non null [M]
*/
inline fun <reified M : Any> M?.nonNullable(): M 
    = this ?: M::class.java.getConstructor().newInstance()
class RandomBar {
    val nonNullId
        get() = System.currentTimeMillis().toString()
    val nullId
        get() = if (System.currentTimeMillis() % 2 == 0L) System.currentTimeMillis().toString() else null
}

class A(cVal: Int?) {
    val bar = RandomBar()
    val a: String?
    val b: String?
    val c: String?

    init {
        a = bar.nullId
        b = bar.nullId.nonNullable().nullable()
        c = bar.nonNullId.nullable()
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_vals_utilize_nullable_delegate_values, "", r##"
import kotlin.random.Random

class A {
    val d: Int? by lazy {
        val randVal = Random.nextInt()
        if (randVal % 2 == 0) randVal else null
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_file_level_vals_are_assigned_a_nullable_value, "", r##"
val fileA: Int? = null
"##, 0);
    crate::typed_case!(does_not_report_when_vals_are_declared_non_nullable, "", r##"
class A {
    val a: Int = 5
}
"##, 0);
    crate::typed_case!(does_not_report_when_vals_are_declared_in_the_constructor, "", r##"
class A(private val a: Int?)
"##, 0);
    crate::typed_case!(reports_when_vals_with_getters_never_return_nullable_values, "", r##"
class A {
    val a: Int?
        get() = 5
    val b: Int?
        get() {
            return 5
        }
    val c: Int?
        get() = foo()

    private fun foo(): Int {
        return 5
    }
}
"##, 3);
    crate::typed_case!(does_not_report_when_vals_with_getters_return_potentially_nullable_values_with_let, "", r##"
import kotlin.random.Random

class A {
    val a: Int?
        get() = Random.nextInt().let { if (it % 2 == 0) it else null }
    val b: Int?
        get() {
            return Random.nextInt().let { if (it % 2 == 0) it else null }
        }
    val c: Int?
        get() = foo()

    private fun foo(): Int? {
        val randInt = Random.nextInt()
        return if (randInt % 2 == 0) randInt else null
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_vals_with_getters_return_potentially_nullable_values, "", r##"
import kotlin.random.Random

class A {
    val a: Int?
        get() = if (System.currentTimeMillis() % 2 == 0L) 1 else null
    val b: Int?
        get() {
            return if (System.currentTimeMillis() % 2 == 0L) 1 else null
        }
    val c: Int?
        get() = foo()

    private fun foo(): Int? {
        val randInt = Random.nextInt()
        return if (randInt % 2 == 0) randInt else null
    }
}
"##, 0);
    crate::typed_case!(does_report_when_vals_with_getters_uses_unnecessary_let, "", r##"
class A {
    val a: Int?
        get() = 1?.let { it }
}
"##, 1);
    crate::typed_case!(does_not_report_on_non_null_properties_of_a_parameterized_type, "", r##"
class P<T>(foo: T) {
    val a: T = foo
    val b: T? = null
}
"##, 0);
    crate::typed_case!(reports_on_properties_of_an_unnecessarily_nullable_parameterized_type, "", r##"
class P<T>(foo: T) {
    val bar: T? = foo
}
"##, 1);
    crate::typed_case!(reports_on_properties_of_an_unnecessarily_nullable_parameterized_type_extending_any, "", r##"
class P<T : Any>(foo: T) {
    val bar: T? = foo
}
"##, 1);
    crate::typed_case!(does_not_report_on_properties_of_a_parameterized_type_which_must_be_nullable, "", r##"
import kotlin.random.Random

class P<T : Any>(private val foo: T) {
    val a: T
        get() = foo
    val b: T? = foo.takeIf { Random.nextBoolean() }
    val c: T?
        get() = foo.takeIf { Random.nextBoolean() }
}
"##, 0);
    crate::typed_case!(does_not_report_on_properties_of_a_parameterized_type_which_resolve_to_nothing, "", r##"
class P<T> {
    val foo: T
        get() = error("")
}
"##, 0);
    crate::typed_case!(reports_on_properties_of_an_unnecessarily_nullable_parameterized_type_which_resolve_to_nothing, "", r##"
class P<T> {
    val foo: T?
        get() = error("")
}
"##, 1);
    crate::typed_case!(does_not_report_open_properties, "", r##"
open class A {
    open val a: Int? = 5
    open var b: Int? = 5
}
"##, 0);
    crate::typed_case!(does_not_report_abstract_properties, "", r##"
abstract class A {
    abstract val a: Int?
    abstract var b: Int?
}
"##, 0);
    crate::typed_case!(does_not_report_nullable_property_whose_initial_assignment_derives_from_unsafe_non_java_variable, "", r##"
class A(msg: String?) {
    private val e = Exception(msg)
    // e.localizedMessage is marked as String! by Kotlin, meaning Kotlin
    // cannot guarantee that it will be non-null, even though it is treated
    // as non-null in Kotlin code.
    private var a: String? = e.localizedMessage
}
"##, 0);
    crate::typed_case!(does_not_report_platform_type_property_without_type_whose_initial_assignment_derives_from_unsafe_non_java_variable, "", r##"
class A(msg: String?) {
    private val e = Exception(msg)
    private var a = e.localizedMessage
}
"##, 0);
    crate::typed_case!(does_report_nullable_properties_whose_initial_assignment_derives_from_non_null_variable, "", r##"
data class B(val msg: String)
class A {
    private val b = B("")
    private var a: String? = b.msg
}
"##, 1);
    crate::typed_case!(does_not_report_nullable_properties_whose_initial_assignment_derives_from_null_variable, "", r##"
data class B(val msg: String?)
class A {
    private val b = B("")
    private var a: String? = b.msg
}
"##, 0);
    crate::typed_case!(does_not_report_non_nullable_properties_whose_initial_assignment_derives_from_non_null_variable, "", r##"
data class B(val msg: String)
class A {
    private val b = B("")
    private var a: String = b.msg
}
"##, 0);
    crate::typed_case!(does_not_report_nullable_property_whose_initial_assignment_derives_from_unsafe_non_java_method_call, "", r##"
class A(msg: String?) {
    private val e = Exception(msg)
    // e.initCause is marked as Throwable! by Kotlin, meaning Kotlin
    // cannot guarantee that it will be non-null, even though it is treated
    // as non-null in Kotlin code.
    private var a: Throwable? = e.initCause(IllegalStateException())
}
"##, 0);
    crate::typed_case!(does_not_report_platform_type_property_without_type_whose_initial_assignment_derives_from_unsafe_non_java_method_call, "", r##"
class A(msg: String?) {
    private val e = Exception(msg)
    // e.initCause is marked as Throwable! by Kotlin, meaning Kotlin
    // cannot guarantee that it will be non-null, even though it is treated
    // as non-null in Kotlin code.
    private var a = e.initCause(IllegalStateException())
}
"##, 0);
    crate::typed_case!(does_report_nullable_properties_whose_initial_assignment_derives_from_non_null_method_call, "", r##"
data class B(private val msg: String) {
    fun sayMsg(): String = msg
}
class A {
    private val b = B("")
    private var a: String? = b.sayMsg()
}
"##, 1);
    crate::typed_case!(does_not_report_nullable_properties_whose_initial_assignment_derives_from_null_method_call, "", r##"
data class B(private val msg: String) {
    fun sayMsg(): String? = msg
}
class A {
    private val b = B("")
    private var a: String? = b.sayMsg()
}
"##, 0);
    crate::typed_case!(does_not_report_non_nullable_properties_whose_initial_assignment_derives_from_non_null_method_call, "", r##"
data class B(private val msg: String) {
    fun sayMsg(): String = msg
}
class A {
    private val b = B("")
    private var a: String = b.sayMsg()
}
"##, 0);
    crate::typed_case!(does_not_report_interface_properties, "", r##"
interface A {
    val a: Int?
    var b: Int?
}
"##, 0);
    crate::typed_case!(reports_when_a_local_var_is_never_assigned_a_nullable_value, "", r##"
fun baz() {
    var g: Int? = 1
}
"##, 1);
    crate::typed_case!(reports_when_a_local_var_is_only_ever_reassigned_non_nullable_values, "", r##"
fun baz() {
    var g: Int? = 1
    g = 2
}
"##, 1);
    crate::typed_case!(reports_a_local_val_with_a_non_nullable_initializer, "", r##"
fun baz() {
    val g: Int? = 1
}
"##, 1);
    crate::typed_case!(does_not_report_when_a_local_var_is_reassigned_a_nullable_value, "", r##"
fun baz() {
    var g: Int? = 1
    g = null
}
"##, 0);
    crate::typed_case!(does_not_report_when_a_local_var_is_initialized_with_null, "", r##"
fun baz() {
    var g: Int? = null
}
"##, 0);
    crate::typed_case!(reports_a_local_var_inside_an_interface_default_method, "", r##"
interface Foo {
    fun bar() {
        var g: Int? = 1
    }
}
"##, 1);
    crate::typed_case!(does_report_when_a_param_is_de_nullified_with_a_postfix_expression, "", r##"
fun foo(a: Int?) {
    val b = a!! + 2
}
"##, 1);
    crate::typed_case!(does_report_when_a_param_is_de_nullified_with_a_dot_qualified_expression, "", r##"
fun foo(a: Int?) {
    val b = a!!.plus(2)
}

fun fizz(b: Int?) = b!!.plus(2)
"##, 2);
    crate::typed_case!(does_report_when_a_de_nullifier_precondition_is_called_on_the_param, "", r##"
fun foo(a: Int?, b: Int?) {
    val aNonNull = requireNotNull(a)
    val c = aNonNull + checkNotNull(b)
}
"##, 2);
    crate::typed_case!(does_not_report_a_double_bang_call_the_field_of_a_non_null_param, "", r##"
class A(val a: Int?)

fun foo(a: A) {
    val b = a.a!! + 2
}
"##, 0);
    crate::typed_case!(does_not_report_on_overridden_function_parameter, "", r##"
interface A {
    fun foo(a: Int?)
}

class B : A {
    override fun foo(a: Int?) {
        val b = a!! + 2
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_the_safe_qualified_expression_is_the_only_expression_of_the_function, "", r##"
class A {
    val foo = "BAR"
}

fun foo(a: A?) = a?.foo
"##, 0);
    crate::typed_case!(does_not_report_when_chained_nullable_call_is_the_only_expression_of_the_function, "", r##"
/**
* Helper function which take non null receiver of type [M] and returns nullable type [M]
*/
fun <M : Any> M.nullable(): M? = if (System.currentTimeMillis() % 2 == 0L) this else null

/**
* Helper function which takes nullable receiver of type [M] and return non null [M]
*/
inline fun <reified M : Any> M?.nonNullable(): M 
    = this ?: M::class.java.getConstructor().newInstance()
class RandomBar {
    val nonNullId
        get() = System.currentTimeMillis().toString()
    val nullId
        get() = if (System.currentTimeMillis() % 2 == 0L) System.currentTimeMillis().toString() else null
}


fun foo1(bar: RandomBar?) = bar?.nullId?.nonNullable()?.nullable()
fun foo2(bar: RandomBar?) = bar?.nonNullId?.nullable()
fun foo3(bar: RandomBar?) = bar?.nonNullId.nonNullable()
"##, 0);
    crate::typed_case!(does_report_when_the_safe_qualified_expression_is_the_only_expression_of_the_function, "", r##"
class A(val foo: String)

fun foo(a: A?) {
    a?.let { println(it.foo) }
}
"##, 1);
    crate::typed_case!(does_not_report_when_the_safe_qualified_expression_is_not_only_expression_of_the_function, "", r##"
class A(val foo: String)

fun foo(a: A?) {
    a?.let { println(it.foo) }
    val b = 5 + 2
}
"##, 0);
    crate::typed_case!(does_not_report_when_the_safe_qualified_expression_is_within_a_lambda, "", r##"
class A {
    fun doFoo(callback: () -> Unit) {
        callback.invoke()
    }
}

fun foo(a: String?, aObj: A) {
    aObj.doFoo {
        a?.let { println("a not null") }
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_the_safe_qualified_expression_is_not_the_only_expression_of_the_function, "", r##"
class A {
    fun doFoo() { println("FOO") }
}

// this fun can do some other work even with a being null
fun foo(a: A?) {
    a?.doFoo()
    val b = 5 + 2
}
"##, 0);
    crate::typed_case!(does_not_report_when_the_safe_qualified_expression_is_the_only_expression_of_the_function_body, "", r##"
class A {
    val foo = "BAR"
}

fun fizz(aObj: A?): String? {
    return aObj?.foo
}
"##, 0);
    crate::typed_case!(does_not_report_when_the_safe_qualified_expression_is_not_only_expression_of_the_function_expression_body, "", r##"
class A {
    val foo = "BAR"
}

fun fizz(aObj: A?): String? {
    val b = 5 + 1
    return aObj?.foo
}
"##, 0);
    crate::typed_case!(does_not_report_when_extension_method_handles_the_nullability, "", r##"
fun foo(a: Int?) {
    a.toString()
}
"##, 0);
    crate::typed_case!(does_report_when_extension_method_does_not_handle_the_nullability, "", r##"
fun foo(a: Int?) {
    a?.toString()
}
"##, 1);
    crate::typed_case!(does_not_report_when_nullable_param_is_passed_to_a_fun, "", r##"
fun Any.log(obj: Any?) = println(this.toString() + obj.toString())
fun foo(a: Int?) {
    1.plus(2).log(a)
}
"##, 0);
    crate::typed_case!(does_not_report_when_nullable_param_is_passed, "", r##"
class A(val foo: String)
fun Int.print(obj: Any?) { repeat(this) { println(obj) } }
fun foo(a: A?) {
    1.plus(2).print(a)
}
"##, 0);
    crate::typed_case!(does_not_report_when_receiver_fun_handles_nullability, "", r##"
fun foo(a: Int?, b: Int) {
    if (b > 10) {
        a.toString()
    }
}
"##, 0);
    crate::typed_case!(does_report_when_receiver_fun_does_not_handle_nullability, "", r##"
fun foo(a: Int?, b: Int) {
    if (b > 10) {
        a?.toString()
    }
}
"##, 1);
    crate::typed_case!(does_not_report_when_receiver_fun_handles_nullability_with_long_chain, "", r##"
fun foo(a: Int?, b: Int) {
    if (b > 10) {
        a?.plus(1).toString()
    }
}
"##, 0);
    crate::typed_case!(does_report_when_receiver_fun_doesn_not_handle_nullability_with_long_chain, "", r##"
fun foo(a: Int?, b: Int) {
    if (b > 10) {
        a?.plus(1)?.toString()
    }
}
"##, 1);
    crate::typed_case!(does_report_when_receiver_val_handles_nullability, "", r##"
val Any?.log: Unit
    get() = println(this?.toString())
fun foo(a: Int?, b: Int) {
    if (b > 10) {
        a.log
    }
}
"##, 0);
    crate::typed_case!(does_report_when_receiver_val_handles_nullability_with_long_chain, "", r##"
val Any?.log: Unit
    get() = println(this?.toString())
fun foo(a: Int?, b: Int) {
    if (b > 10) {
        a?.plus(1).log
    }
}
"##, 0);
    crate::typed_case!(does_report_when_receiver_val_does_not_not_handle_nullability, "", r##"
val Any.log: Unit
    get() = println(this.toString())
fun foo(a: Int?, b: Int) {
    if (b > 10) {
        a?.plus(1)?.log
    }
}
"##, 1);
    crate::typed_case!(does_report_when_receiver_val_does_not_not_handle_nullability_with_long_chain, "", r##"
val Any.log: Unit
    get() = println(this.toString())
fun foo(a: Int?, b: Int) {
    if (b > 10) {
        a?.plus(1)?.log
    }
}
"##, 1);
    crate::typed_case!(does_not_report_when_the_parameter_is_checked_on_nullity, "", r##"
fun foo(a: Int?) {
    when {
        a == null -> println("a is null")
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_the_parameter_is_checked_on_nullity_in_a_reversed_manner, "", r##"
fun foo(a: Int?) {
    when {
        null == a -> println("a is null")
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_the_parameter_is_checked_on_nullity_with_multiple_clauses, "", r##"
fun foo(a: Int?, other: Int) {
    when {
        a == null && other % 2 == 0 -> println("a is null")
    }
}
"##, 0);
    crate::typed_case!(does_report_when_the_parameter_is_only_checked_on_non_nullity, "", r##"
fun foo(a: Int?) {
    when {
        a != null -> println(2 + a)
    }
}
"##, 1);
    crate::typed_case!(does_report_when_the_parameter_is_only_checked_on_non_nullity_with_and_condition, "", r##"
fun foo(a: Int?) {
    when {
        a != null && a % 2 == 0 -> println(2 + a)
    }
}
"##, 1);
    crate::typed_case!(does_not_report_when_the_parameter_is_checked_on_non_nullity_with_or_condition, "", r##"
fun foo(a: Int?, other: Int) {
    when {
        a != null || other % 2 == 0 -> println(2 + other)
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_the_parameter_is_checked_on_non_nullity_inside_braces_with_or_condition, "", r##"
fun foo(a: Int?, other: Int) {
    when {
        (a != null) || other % 2 == 0 -> println(2 + other)
    }
}
"##, 0);
    crate::typed_case!(doesn_t_report_when_the_parameter_is_checked_on_non_null_with_or_condition_nested_1_lvl_deep, "", r##"
fun foo(a: Int?, other: Int, other1: Int) {
    when {
        other1 % 3 == 0 && (a != null || other % 2 == 0) -> println(2 + other)
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_the_parameter_is_checked_on_non_nullity_with_an_else_statement, "", r##"
fun foo(a: Int?) {
    when {
        a != null -> println(2 + a)
        else -> println("a is null")
    }
}
"##, 0);
    crate::typed_case!(does_report_when_the_parameter_chained_call_does_not_handle_null, "", r##"
/**
* Helper function which take non null receiver of type [M] and returns nullable type [M]
*/
fun <M : Any> M.nullable(): M? = if (System.currentTimeMillis() % 2 == 0L) this else null

/**
* Helper function which takes nullable receiver of type [M] and return non null [M]
*/
inline fun <reified M : Any> M?.nonNullable(): M 
    = this ?: M::class.java.getConstructor().newInstance()
class RandomBar {
    val nonNullId
        get() = System.currentTimeMillis().toString()
    val nullId
        get() = if (System.currentTimeMillis() % 2 == 0L) System.currentTimeMillis().toString() else null
}

fun foo(a: RandomBar?) {
    when {
        a?.nullId?.length == 0 -> println("doesn't handle when a is null")
        a?.nonNullId?.nullable() != null -> println("does not handle a is null case")
    }
}
"##, 1);
    crate::typed_case!(does_report_when_parameter_is_not_checked_for_nullability_in_boolean_conditions, "", r##"
class A {
    operator fun not() = this
}

var c = 100
fun test(a: A, b: A?) {
    when {
        b != null && !b != a -> {
            println("doesn't handle null")
        }
        (b != null) && !b != a -> {
            println("doesn't handle null")
        }
        (c > 10 || (b != null && !b != a)) -> {
            println("doesn't handle null")
        }
    }
}
"##, 1);
    crate::typed_case!(does_not_report_when_parameter_handles_for_nullability_with_not_operator, "", r##"
operator fun A?.not() = this
class A

fun test(a: A, b: A?) {
    when {
        !b != a -> {
            println("handles b is null/non-null case")
        }
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_parameter_handles_for_null_with_get_operator, "", r##"
operator fun A?.get(key: String) = this
class A

fun test(a: A, b: A?) {
    when {
        b[""] != a -> {
            println("handles b is null/non-null case")
        }
    }
}
"##, 0);
    crate::typed_case!(does_not_report_on_nullable_type_matching, "", r##"
fun foo(a: Int?) {
    when {
        a !is Int -> println("a is null")
    }
}

fun fizz(b: Int?) {
    when {
        b is Int? -> println("b is null")
    }
}
"##, 0);
    crate::typed_case!(does_report_on_non_null_type_matching, "", r##"
fun foo(a: Int?) {
    when {
        a is Int -> println(2 + a)
    }
}
"##, 1);
    crate::typed_case!(does_report_on_non_null_type_matching_with_multiple_clauses, "", r##"
fun foo(a: Int?) {
    when {
        a is Int && a % 2 == 0 -> println(2 + a)
    }
}
"##, 1);
    crate::typed_case!(does_not_report_on_non_null_type_matching_with_an_else_statement, "", r##"
fun foo(a: Int?) {
    when {
        a is Int -> println(2 + a)
        else -> println("a is null")
    }
}
"##, 0);
    crate::typed_case!(does_not_report_for_issue_5629, "", r##"
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.random.Random

suspend inline fun log(msg: () -> String) {
  delay(1_000)
  println(msg())
}

@Suppress("MayBeConstant") 
val SHARED_FLOW_DEFAULT_BUFFER = 64

fun <T> bufferedSharedFlow(
  capacity: Int = SHARED_FLOW_DEFAULT_BUFFER,
  onBufferOverflow: BufferOverflow = BufferOverflow.SUSPEND
) =
  MutableSharedFlow<T>(extraBufferCapacity = capacity, onBufferOverflow = onBufferOverflow)

sealed class BarType {
  object One : BarType()
  object Two : BarType()
}

class Bar {
  val type
    get() = when(System.currentTimeMillis()) {
      0L -> BarType.One
      else -> BarType.Two
    }
}

internal interface BarHelper {
  suspend fun findNextBar(targetBar: Bar? = null): Bar?
}

internal class BarHelperImpl : BarHelper {
  override suspend fun findNextBar(targetBar: Bar?): Bar? {
    val bars = listOf(Bar(), Bar())
    val nextBar =
      bars
        .find { bar ->
          bar.type is BarType.One && when(val type = bar.type) {
            is BarType.One -> withContext(Dispatchers.IO) {
              type == BarType.One
            }

            else -> true
          }
        }

    val isRandomTrue = Random.nextBoolean()

    return when {
      isRandomTrue -> nextBar

      else -> targetBar ?: nextBar
    }
  }
}

internal interface Foo {
  suspend fun foo(bar: Bar? = null): Bar?
}

internal interface Baz {
  fun baz(): Flow<Bar?>
}

internal class BazImpl : Baz {
  private val b = bufferedSharedFlow<Bar?>(capacity = 1)

  override fun baz() = b
}

internal interface Bang

internal class BangImpl(
  private val baz: Baz,
  private val barHelper: BarHelper,
  private val scope: CoroutineScope
) {
  fun start() {
    with(scope) {
      launch {
        bang()
      }
    }
  }

  private fun CoroutineScope.bang() {
    launch {
      baz
        .baz()
        .collect { bar ->
          log { "Bang (bar=$bar)" }

          handleBar(barHelper.findNextBar(bar))
        }
    }
  }

  private suspend fun handleBar(bar: Bar?) { // error is on this line
    when(bar?.type) {
      BarType.One -> log { "One" }
      BarType.Two -> log { "Two" }
      null -> log { "Null" }
    }
  }
}
"##, 0);
    crate::typed_case!(does_not_report_when_the_parameter_is_checked_on_nullity_2, "", r##"
fun foo(a: Int?) {
    when (a) {
        null -> println("a is null")
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_else_handles_null_case_with_non_null_property, "", r##"
/**
* Helper function which take non null receiver of type [M] and returns nullable type [M]
*/
fun <M : Any> M.nullable(): M? = if (System.currentTimeMillis() % 2 == 0L) this else null

/**
* Helper function which takes nullable receiver of type [M] and return non null [M]
*/
inline fun <reified M : Any> M?.nonNullable(): M 
    = this ?: M::class.java.getConstructor().newInstance()
class RandomBar {
    val nonNullId
        get() = System.currentTimeMillis().toString()
    val nullId
        get() = if (System.currentTimeMillis() % 2 == 0L) System.currentTimeMillis().toString() else null
}

fun foo(a: RandomBar?) {
    when(a?.nonNullId) {
        is String -> println("")
        else -> println("a is null")
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_else_handles_null_case_with_nullable_property, "", r##"
/**
* Helper function which take non null receiver of type [M] and returns nullable type [M]
*/
fun <M : Any> M.nullable(): M? = if (System.currentTimeMillis() % 2 == 0L) this else null

/**
* Helper function which takes nullable receiver of type [M] and return non null [M]
*/
inline fun <reified M : Any> M?.nonNullable(): M 
    = this ?: M::class.java.getConstructor().newInstance()
class RandomBar {
    val nonNullId
        get() = System.currentTimeMillis().toString()
    val nullId
        get() = if (System.currentTimeMillis() % 2 == 0L) System.currentTimeMillis().toString() else null
}

fun foo(a: RandomBar?) {
    when(a?.nullId) {
        is String -> println("")
        else -> println("a is null")
    }
}
"##, 0);
    crate::typed_case!(does_report_when_null_case_is_not_handled_in_chained_call, "", r##"
/**
* Helper function which take non null receiver of type [M] and returns nullable type [M]
*/
fun <M : Any> M.nullable(): M? = if (System.currentTimeMillis() % 2 == 0L) this else null

/**
* Helper function which takes nullable receiver of type [M] and return non null [M]
*/
inline fun <reified M : Any> M?.nonNullable(): M 
    = this ?: M::class.java.getConstructor().newInstance()
class RandomBar {
    val nonNullId
        get() = System.currentTimeMillis().toString()
    val nullId
        get() = if (System.currentTimeMillis() % 2 == 0L) System.currentTimeMillis().toString() else null
}

fun foo(a: RandomBar?) {
    when(a?.nullId?.nullable()) {
        is String -> println("")
    }
}
"##, 1);
    crate::typed_case!(does_not_report_when_null_case_is_handled_in_chained_call, "", r##"
/**
* Helper function which take non null receiver of type [M] and returns nullable type [M]
*/
fun <M : Any> M.nullable(): M? = if (System.currentTimeMillis() % 2 == 0L) this else null

/**
* Helper function which takes nullable receiver of type [M] and return non null [M]
*/
inline fun <reified M : Any> M?.nonNullable(): M 
    = this ?: M::class.java.getConstructor().newInstance()
class RandomBar {
    val nonNullId
        get() = System.currentTimeMillis().toString()
    val nullId
        get() = if (System.currentTimeMillis() % 2 == 0L) System.currentTimeMillis().toString() else null
}

fun foo(a: RandomBar?) {
    when(a?.nullId?.nullable()) {
        null -> println("")
    }
}
"##, 0);
    crate::typed_case!(does_report_when_null_case_is_handled_in_unsafe_non_nullable_chained_call, "", r##"
/**
* Helper function which take non null receiver of type [M] and returns nullable type [M]
*/
fun <M : Any> M.nullable(): M? = if (System.currentTimeMillis() % 2 == 0L) this else null

/**
* Helper function which takes nullable receiver of type [M] and return non null [M]
*/
inline fun <reified M : Any> M?.nonNullable(): M 
    = this ?: M::class.java.getConstructor().newInstance()
class RandomBar {
    val nonNullId
        get() = System.currentTimeMillis().toString()
    val nullId
        get() = if (System.currentTimeMillis() % 2 == 0L) System.currentTimeMillis().toString() else null
}

fun foo(a: RandomBar?) {
    when(a!!.nonNullId.nullable()) {
        null -> println("")
    }
}
"##, 1);
    crate::typed_case!(does_report_when_null_case_is_handled_in_unsafe_nullable_chained_call, "", r##"
/**
* Helper function which take non null receiver of type [M] and returns nullable type [M]
*/
fun <M : Any> M.nullable(): M? = if (System.currentTimeMillis() % 2 == 0L) this else null

/**
* Helper function which takes nullable receiver of type [M] and return non null [M]
*/
inline fun <reified M : Any> M?.nonNullable(): M 
    = this ?: M::class.java.getConstructor().newInstance()
class RandomBar {
    val nonNullId
        get() = System.currentTimeMillis().toString()
    val nullId
        get() = if (System.currentTimeMillis() % 2 == 0L) System.currentTimeMillis().toString() else null
}

fun foo(a: RandomBar?) {
    when(a!!.nullId?.nullable()) {
        null -> println("")
    }
}
"##, 1);
    crate::typed_case!(does_not_report_when_prefix_operator_takes_null, "", r##"
operator fun A?.not() = false
class A
fun foo(a: A?) {
    when(!a) {
        true -> println("handles a is null/non-null case")
        false -> println("handles a is null/non-null case")
    }
}
"##, 0);
    crate::typed_case!(does_report_when_suffix_operator_returns_null_and_null_is_not_handled, "", r##"
operator fun A?.get(key: String) = this
class A
fun foo(a: A?) {
    when(a[""]) {
        is A -> println("handles a is non-null case")
    }
}
"##, 1);
    crate::typed_case!(does_not_report_when_suffix_operator_returns_null_and_null_is_handled, "", r##"
operator fun A?.get(key: String) = this
class A
fun foo(a: A?) {
    when(a[""]) {
        is A -> println("handles only a is non-null case")
        null -> println("handles only a is non-null case")
    }
}
"##, 0);
    crate::typed_case!(does_not_report_on_nullable_type_matching_2, "", r##"
fun foo(a: Int?) {
    when (a) {
        !is Int -> println("a is null")
    }
}

fun fizz(b: Int?) {
    when (b) {
        is Int? -> println("b is null")
    }
}
"##, 0);
    crate::typed_case!(does_report_on_non_null_type_matching_2, "", r##"
fun foo(a: Int?) {
    when(a) {
        is Int -> println(2 + a)
    }
}
"##, 1);
    crate::typed_case!(does_not_report_on_non_null_type_matching_with_an_else_statement_2, "", r##"
fun foo(a: Int?) {
    when(a) {
        is Int -> println(2 + a)
        else -> println("a is null")
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_the_parameter_is_checked_on_nullity_3, "", r##"
fun foo(a: Int?) {
    if (a == null) {
        println("'a' is null")
    }
}

fun fizz(a: Int?) {
    if (null == a) {
        println("'a' is null")
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_the_if_check_is_in_the_else_statement, "", r##"
fun foo(num: Int, a: Int?) {
    if (num % 2 == 0) {
        println("'num' is even")
    } else if (a == null) {
        println("'a' is null")
    }
}
"##, 0);
    crate::typed_case!(does_report_when_the_parameter_is_only_checked_on_non_nullity_in_a_function, "", r##"
fun foo(a: Int?) {
    if (a != null) {
        println(a + 5)
    }
}

fun fizz(a: Int?) {
    if (null != a) {
        println(a + 5)
    }
}
"##, 2);
    crate::typed_case!(does_report_when_the_parameter_is_only_checked_on_non_nullity_with_multiple_clauses, "", r##"
fun foo(a: Int?, other: Int) {
    if (a != null && other % 2 == 0) {
        println(a + 5)
    }
}
"##, 1);
    crate::typed_case!(does_report_null_check_returning_unit_type, "", r##"
fun foo(a: Int?) {
    if (a == null) return
    println(a)
}
"##, 1);
    crate::typed_case!(does_report_null_check_returning_unit_type_in_block, "", r##"
fun foo(a: Int?) {
    if (a == null) { return }
    println(a)
}
"##, 1);
    crate::typed_case!(does_not_report_guard_statement_with_side_effect_ahead, "", r##"
fun foo(a: Int?) {
    println("side effect")
    if (a == null) return
    println(a)
}
"##, 0);
    crate::typed_case!(does_not_report_null_check_returning_non_unit_type, "", r##"
fun foo(a: Int?): Int {
    if (a == null) return 0
    println(a)
    return a
}
"##, 0);
    crate::typed_case!(does_not_report_when_the_parameter_is_checked_on_non_nullity_with_an_else_statement_2, "", r##"
fun foo(a: Int?) {
    if (a != null) {
        println(a + 5)
    } else {
        println(5)
    }
}
"##, 0);
    crate::typed_case!(does_not_report_when_there_are_other_expressions_after_the_non_null_check, "", r##"
fun foo(a: Int?) {
    if (a != null) {
        println(a + 5)
    }
    val b = 5 + 2
}
"##, 0);
}
