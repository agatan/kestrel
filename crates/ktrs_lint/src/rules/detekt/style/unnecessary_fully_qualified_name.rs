//! Port of detekt UnnecessaryFullyQualifiedName (detekt contributors, Apache-2.0),
//! v2.0.0-alpha.6. Modified: translated to Rust.
//!
//! A qualified type, class literal or call is reported when its text starts with the package of
//! what it resolves to, unless it is ignored by configuration or importing it would clash with
//! another symbol of the same simple name visible at that position (explicit imports, the
//! package, enclosing declarations and classes; default imports are overridden by an import).
use crate::psi::{unquote, Psi};
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::JavaRegex;
use crate::rules::detekt::style::util_part1::{fully_qualified_name_glob_to_regex, imported_fq_name};
use ktrs_semantic::{Semantic, Symbol, SymbolHandle, SymbolKind};
use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "UnnecessaryFullyQualifiedName",
            rule_set: "style",
            description: "Unnecessary fully qualified names make code harder to read. Use imports instead.",
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config| {
            let key = "ignoredFullyQualifiedNames";
            let mut globs = config.str_list_or(key, &[]);
            let mut seen = std::collections::HashSet::new();
            globs.retain(|g| seen.insert(g.clone()));
            let ignored = globs.iter().map(|g| fully_qualified_name_glob_to_regex(meta, key, g)).collect();
            Box::new(UnnecessaryFullyQualifiedName { meta: meta.clone(), ignored })
        },
    }
}

struct UnnecessaryFullyQualifiedName {
    meta: RuleMeta,
    ignored: Vec<JavaRegex>,
}

impl Rule for UnnecessaryFullyQualifiedName {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let mut findings = Vec::new();
        for n in t.descendants(NodeId::ROOT) {
            if !matches!(t.kind(n), USER_TYPE | CLASS_LITERAL_EXPRESSION | DOT_QUALIFIED_EXPRESSION) || is_in_import_package_or_string(t, n) {
                continue;
            }
            let finding = match t.kind(n) {
                USER_TYPE => self.user_type(t, sem, n),
                CLASS_LITERAL_EXPRESSION => self.class_literal(t, sem, n),
                _ => self.dot_qualified(t, sem, n),
            };
            findings.extend(finding);
        }
        for (node, message) in findings {
            ctx.report(node, message);
        }
    }
}

type Finding = (NodeId, String);

/// What a qualified name resolves to, as far as this rule is concerned.
enum Resolved<'a> {
    Class(Symbol<'a>),
    /// A constructor of the class.
    Constructor(Symbol<'a>),
    Callable(Symbol<'a>),
}

impl<'a> Resolved<'a> {
    /// The class standing for the symbol in collision checks (`findClass(containingClassId)`
    /// for constructors).
    fn collision_symbol(&self) -> Symbol<'a> {
        match self {
            Resolved::Class(c) | Resolved::Constructor(c) | Resolved::Callable(c) => *c,
        }
    }

    /// `ignoredFqNameCandidate()`.
    fn ignored_candidate(&self) -> Option<String> {
        let s = match self {
            Resolved::Class(c) | Resolved::Constructor(c) => c.fq_name(),
            Resolved::Callable(c) => match member_class_id(*c) {
                Some(class) => class_fq(&class),
                None => c.fq_name(),
            },
        };
        (!s.is_empty()).then_some(s)
    }

    /// `packageFqName()`, `None` for the root package.
    fn package(&self) -> Option<String> {
        let id = self.collision_symbol().info().id;
        let package = match self {
            Resolved::Callable(c) if member_class_id(*c).is_none() => id.rsplit_once('/').map(|(p, _)| p.to_owned()),
            Resolved::Callable(c) => member_class_id(*c).and_then(|class| class.rsplit_once('/').map(|(p, _)| p.to_owned())),
            _ => id.rsplit_once('/').map(|(p, _)| p.to_owned()),
        }?;
        Some(package.replace('/', "."))
    }
}

impl UnnecessaryFullyQualifiedName {
    fn is_ignored(&self, resolved: &Resolved<'_>) -> bool {
        resolved.ignored_candidate().is_some_and(|c| self.ignored.iter().any(|r| r.matches(&c)))
    }

    fn user_type(&self, t: &SyntaxTree, sem: Semantic<'_>, ty: NodeId) -> Option<Finding> {
        // Only the full type of `java.util.Map.Entry`, not its qualifier `java.util.Map`.
        if t.parent(ty).is_some_and(|p| t.kind(p) == USER_TYPE && t.first_child_of_kind(p, USER_TYPE) == Some(ty)) {
            return None;
        }
        let text = t.node_text(ty);
        if !text.contains('.') {
            return None;
        }
        let class = sem.class_type(&user_type_fq(t, ty)?)?.class_symbol()?;
        let resolved = Resolved::Class(class);
        if self.is_ignored(&resolved) || !text.starts_with(&resolved.package()?) || has_name_collision(t, sem, ty, &resolved) {
            return None;
        }
        let qualified = text.split('<').next().unwrap_or(text);
        Some((ty, format!("Fully qualified class name '{qualified}' can be replaced with an import.")))
    }

    fn class_literal(&self, t: &SyntaxTree, sem: Semantic<'_>, literal: NodeId) -> Option<Finding> {
        let receiver = t.first_expression_child(literal)?;
        let text = t.node_text(receiver);
        if !text.contains('.') {
            return None;
        }
        // `receiverExpression.expressionType`: the class of the literal's `KClass<T>`.
        let resolved = Resolved::Class(sem.expression_type(literal)?.argument(0)?.class_symbol()?);
        if self.is_ignored(&resolved) || !text.starts_with(&format!("{}.", resolved.package()?)) || has_name_collision(t, sem, literal, &resolved) {
            return None;
        }
        Some((receiver, format!("Fully qualified class reference '{text}' can be replaced with an import.")))
    }

    fn dot_qualified(&self, t: &SyntaxTree, sem: Semantic<'_>, e: NodeId) -> Option<Finding> {
        // Only the outermost expression of a chain.
        if t.parent(e).is_some_and(|p| t.kind(p) == DOT_QUALIFIED_EXPRESSION && t.receiver_expression(p) == Some(e)) {
            return None;
        }
        let receiver = t.receiver_expression(e)?;
        let receiver_text = t.node_text(receiver);
        let selector = t.selector_expression(e)?;
        let selector_text = match t.kind(selector) {
            CALL_EXPRESSION => t.callee_expression(selector).map(|c| t.node_text(c)).unwrap_or(t.node_text(selector)),
            _ => t.node_text(selector),
        };
        let symbol = sem.call(e)?.symbol();
        let resolved = if symbol.kind() == SymbolKind::Constructor {
            Resolved::Constructor(find_class(sem, &symbol.info().containing_class?)?)
        } else {
            Resolved::Callable(symbol)
        };
        if self.is_ignored(&resolved) || !receiver_text.starts_with(&resolved.package()?) {
            return None;
        }
        // `val kotlin = Foo(); kotlin.run { }` calls on a variable, not a package.
        if leftmost_reference(t, receiver).and_then(|r| sem.reference(r)).is_some_and(|s| s.kind().is_variable()) {
            return None;
        }
        let class_id = match &resolved {
            Resolved::Callable(c) => member_class_id(*c),
            _ => None,
        };
        let to_check = match &class_id {
            Some(class) => find_class(sem, &class_fq(class)).map(Resolved::Class).unwrap_or(resolved),
            None => resolved,
        };
        if has_name_collision(t, sem, e, &to_check) {
            return None;
        }
        Some(match class_id {
            Some(_) => (receiver, format!("Fully qualified class reference '{receiver_text}' can be replaced with an import.")),
            None => {
                let kind = if matches!(to_check, Resolved::Constructor(_)) { "class reference" } else { "function call" };
                (e, format!("Fully qualified {kind} '{receiver_text}.{selector_text}' can be replaced with an import."))
            }
        })
    }
}

fn is_in_import_package_or_string(t: &SyntaxTree, n: NodeId) -> bool {
    std::iter::once(n).chain(t.ancestors(n)).any(|a| matches!(t.kind(a), IMPORT_DIRECTIVE | PACKAGE_DIRECTIVE | STRING_TEMPLATE))
}

/// The qualified name of a user type without type arguments (`java.util.Map.Entry`).
fn user_type_fq(t: &SyntaxTree, ty: NodeId) -> Option<String> {
    let name = t.first_child_of_kind(ty, REFERENCE_EXPRESSION).and_then(|r| t.first_child_of_kind(r, IDENTIFIER)).map(|i| unquote(t.node_text(i)))?;
    match t.first_child_of_kind(ty, USER_TYPE) {
        Some(q) => Some(format!("{}.{name}", user_type_fq(t, q)?)),
        None => Some(name.to_owned()),
    }
}

/// `callableId.classId` of a member callable, in `ClassId` form (`java/util/Map.Entry`).
fn member_class_id(c: Symbol<'_>) -> Option<String> {
    let info = c.info();
    info.id.strip_suffix(&info.name)?.strip_suffix('.').map(str::to_owned)
}

fn class_fq(class_id: &str) -> String {
    class_id.replace('/', ".")
}

/// `findClass(classId)`.
fn find_class<'a>(sem: Semantic<'a>, fq: &str) -> Option<Symbol<'a>> {
    sem.class_type(fq)?.class_symbol()
}

/// `leftmostReference(receiver)`.
fn leftmost_reference(t: &SyntaxTree, e: NodeId) -> Option<NodeId> {
    match t.kind(e) {
        REFERENCE_EXPRESSION => Some(e),
        DOT_QUALIFIED_EXPRESSION => leftmost_reference(t, t.receiver_expression(e)?),
        _ => None,
    }
}

/// `hasNameCollision(element, symbol)`.
fn has_name_collision(t: &SyntaxTree, sem: Semantic<'_>, element: NodeId, resolved: &Resolved<'_>) -> bool {
    let symbol = resolved.collision_symbol();
    let name = symbol.info().name;
    if !matches!(resolved, Resolved::Callable(_)) && is_shadowed_by_type_parameter(t, element, &name) {
        return true;
    }
    if visible_symbols(t, sem, element, &name).into_iter().any(|s| s != symbol.handle) {
        return true;
    }
    // Importing a nested class through an outer class whose name is taken is ambiguous too.
    if matches!(resolved, Resolved::Callable(_)) {
        return false;
    }
    let mut outer = symbol.info().containing_class;
    while let Some(fq) = outer {
        let Some(class) = find_class(sem, &fq) else { break };
        if has_name_collision(t, sem, element, &Resolved::Class(class)) {
            return true;
        }
        outer = class.info().containing_class;
    }
    false
}

fn is_shadowed_by_type_parameter(t: &SyntaxTree, element: NodeId, name: &str) -> bool {
    t.ancestors(element)
        .filter_map(|a| t.first_child_of_kind(a, TYPE_PARAMETER_LIST))
        .flat_map(|l| t.children(l).filter(|&p| t.kind(p) == TYPE_PARAMETER))
        .any(|p| t.name(p) == Some(name))
}

/// Classifiers and callables named `name` in the scope at `element`, except default imports
/// (`scopeContext(element).compositeScope { it !is Default*ImportingScope }`).
fn visible_symbols(t: &SyntaxTree, sem: Semantic<'_>, element: NodeId, name: &str) -> Vec<SymbolHandle> {
    let mut out = Vec::new();
    let package_members = |package: &str, out: &mut Vec<SymbolHandle>| {
        let fq = if package.is_empty() { name.to_owned() } else { format!("{package}.{name}") };
        out.extend(find_class(sem, &fq).filter(|c| c.fq_name() == fq).map(|c| c.handle));
        out.extend(sem.top_level_callables(package, name).into_iter().map(|c| c.handle));
    };
    // Explicit imports.
    for d in t.descendants(NodeId::ROOT).filter(|&n| t.kind(n) == IMPORT_DIRECTIVE) {
        let Some(fq) = imported_fq_name(t, d) else { continue };
        if t.first_child_of_kind(d, MUL).is_some() {
            package_members(&fq, &mut out);
            continue;
        }
        let alias = t.first_child_of_kind(d, IMPORT_ALIAS).and_then(|a| t.first_child_of_kind(a, IDENTIFIER)).map(|i| unquote(t.node_text(i)));
        let (package, imported) = fq.rsplit_once('.').unwrap_or(("", &fq));
        if alias.unwrap_or(imported) != name {
            continue;
        }
        out.extend(find_class(sem, &fq).filter(|c| c.fq_name() == fq).map(|c| c.handle));
        out.extend(sem.top_level_callables(package, imported).into_iter().map(|c| c.handle));
    }
    // The package of the file.
    package_members(&t.package_name(), &mut out);
    // Enclosing declarations.
    let mut child = element;
    for a in t.ancestors(element) {
        match t.kind(a) {
            CLASS | OBJECT_DECLARATION if t.kind(child) == CLASS_BODY => {
                if let Some(class) = sem.declaration(a) {
                    class_scope(class, name, &mut out);
                }
            }
            BLOCK => {
                for s in t.children(a).take_while(|&s| s != child) {
                    if matches!(t.kind(s), PROPERTY | FUN | CLASS | OBJECT_DECLARATION | TYPEALIAS) && t.name(s) == Some(name) {
                        out.extend(sem.declaration(s).map(|d| d.handle));
                    }
                }
            }
            FUN | SECONDARY_CONSTRUCTOR | PROPERTY_ACCESSOR | FUNCTION_LITERAL => {
                for p in t.value_parameters(a) {
                    if t.name(p) == Some(name) {
                        out.extend(sem.declaration(p).map(|d| d.handle));
                    }
                }
            }
            _ => {}
        }
        child = a;
    }
    out
}

/// Members of a class visible inside its body: its own and inherited callables, its nested
/// classifiers, those of its supertypes and of its companion object.
fn class_scope(class: Symbol<'_>, name: &str, out: &mut Vec<SymbolHandle>) {
    let named = |s: &Symbol<'_>| s.info().name == name && s.kind() != SymbolKind::Constructor;
    out.extend(class.member_scope_callables().into_iter().filter(named).map(|s| s.handle));
    let mut classes = vec![class];
    let mut seen = Vec::new();
    while let Some(c) = classes.pop() {
        if seen.contains(&c.handle) {
            continue;
        }
        seen.push(c.handle);
        for m in c.declared_members() {
            if m.kind().is_class_like() && named(&m) {
                out.push(m.handle);
            }
            if m.info().modifiers.is_companion {
                out.extend(m.member_scope_callables().into_iter().filter(named).map(|s| s.handle));
                out.extend(m.declared_members().into_iter().filter(|s| s.kind().is_class_like() && named(s)).map(|s| s.handle));
            }
        }
        classes.extend(c.supertypes().into_iter().filter_map(|t| t.class_symbol()));
    }
}

#[cfg(test)]
mod tests {
    use crate::rules::detekt::test_util::{lint_typed_files, messages, starts, trim_indent};

    fn lint(cfg: &str, code: &str, extra: &[&str]) -> Option<Vec<crate::engine::Issue>> {
        let extra: Vec<String> = extra.iter().map(|e| trim_indent(e)).collect();
        let extra: Vec<&str> = extra.iter().map(String::as_str).collect();
        lint_typed_files(super::provider(), cfg, &trim_indent(code), &extra)
    }

    /// `lintWithContext(env, code, *extra)` has `n` findings.
    macro_rules! case {
        ($name:ident, $cfg:expr, $code:expr, [$($extra:expr),*], $n:expr) => {
            #[test]
            fn $name() {
                let Some(issues) = lint($cfg, $code, &[$($extra),*]) else { return };
                assert_eq!(issues.len(), $n, "{:#?} {:?}", messages(&issues), starts(&issues));
            }
        };
    }

    /// A single finding with the given message (and start location).
    macro_rules! message_case {
        ($name:ident, $cfg:expr, $code:expr, [$($extra:expr),*], $message:expr, $start:expr) => {
            #[test]
            fn $name() {
                let Some(issues) = lint($cfg, $code, &[$($extra),*]) else { return };
                assert_eq!(messages(&issues), vec![$message], "{:?}", starts(&issues));
                let start: Option<(u32, u32)> = $start;
                if let Some(start) = start {
                    assert_eq!(starts(&issues), vec![start]);
                }
            }
        };
    }

    /// The findings' start locations satisfy a predicate.
    macro_rules! starts_case {
        ($name:ident, $cfg:expr, $code:expr, [$($extra:expr),*], $check:expr) => {
            #[test]
            fn $name() {
                let Some(issues) = lint($cfg, $code, &[$($extra),*]) else { return };
                let check: fn(Vec<(u32, u32)>) -> bool = $check;
                assert!(check(starts(&issues)), "{:#?} {:?}", messages(&issues), starts(&issues));
            }
        };
    }

    case!(reports_fully_qualified_class_names_in_return_types, "", r##"
class Test {
    fun method(): java.util.ArrayList<String> {
        return java.util.ArrayList()
    }
}
"##, [], 2);
    case!(reports_fully_qualified_class_names_in_variable_declarations, "", r##"
class Test {
    val list: java.util.ArrayList<String> = java.util.ArrayList()
}
"##, [], 2);
    case!(reports_fully_qualified_names_starting_with_non_standard_packages, "", r##"
package asdf.server.foo

class Bar

class Test {
    val svc: asdf.server.foo.Bar = asdf.server.foo.Bar()
}
"##, [], 2);
    case!(does_not_report_fully_qualified_class_names_in_type_annotations_when_ignored_1, "ignoredFullyQualifiedNames: ['java.util.ArrayList']", r##"
class Test {
    fun method(): java.util.ArrayList<String> {
        val list: java.util.ArrayList<String> = java.util.ArrayList()
        return java.util.ArrayList()
    }
}
"##, [], 0);
    case!(does_not_report_fully_qualified_class_names_in_type_annotations_when_ignored_2, "ignoredFullyQualifiedNames: ['java.util.*List']", r##"
class Test {
    fun method(): java.util.ArrayList<String> {
        val list: java.util.ArrayList<String> = java.util.ArrayList()
        return java.util.ArrayList()
    }
}
"##, [], 0);
    case!(does_not_report_fully_qualified_class_names_in_type_annotations_when_ignored_3, "ignoredFullyQualifiedNames: ['java.util.*']", r##"
class Test {
    fun method(): java.util.ArrayList<String> {
        val list: java.util.ArrayList<String> = java.util.ArrayList()
        return java.util.ArrayList()
    }
}
"##, [], 0);
    case!(does_not_report_fully_qualified_class_names_in_type_annotations_when_ignored_4, "ignoredFullyQualifiedNames: ['java.**.*']", r##"
class Test {
    fun method(): java.util.ArrayList<String> {
        val list: java.util.ArrayList<String> = java.util.ArrayList()
        return java.util.ArrayList()
    }
}
"##, [], 0);
    case!(reports_fully_qualified_class_names_in_static_method_calls, "", r##"
class Test {
    fun method() {
        val date = java.time.LocalDate.now()
        val list = java.util.Collections.emptyList<String>()
    }
}
"##, [], 2);
    case!(does_not_report_fully_qualified_class_names_in_static_method_calls_when_ignored_1, "ignoredFullyQualifiedNames: ['java.time.LocalDate', 'java.util.Collections']", r##"
class Test {
    fun method() {
        val date = java.time.LocalDate.now()
        val list = java.util.Collections.emptyList<String>()
    }
}
"##, [], 0);
    case!(does_not_report_fully_qualified_class_names_in_static_method_calls_when_ignored_2, "ignoredFullyQualifiedNames: ['java.time.*', 'java.util.*']", r##"
class Test {
    fun method() {
        val date = java.time.LocalDate.now()
        val list = java.util.Collections.emptyList<String>()
    }
}
"##, [], 0);
    case!(does_not_report_simple_class_names_without_packages, "", r##"
class Test {
    val name: String = "test"
    fun method(): Int = 42
}
"##, [], 0);
    case!(does_not_report_method_calls_on_objects_with_single_dot, "", r##"
object MyObject {
    fun doSomething() = "done"
}

object Helper {
    fun getValue() = 42
}

class Test {
    fun method() {
        val result = MyObject.doSomething()
        val value = Helper.getValue()
    }
}
"##, [], 0);
    case!(does_not_report_imports_themselves, "", r##"
import java.util.ArrayList
import java.time.LocalDate
import java.util.concurrent.TimeUnit

class Test {
    fun method(): ArrayList<String> {
        return ArrayList()
    }
}
"##, [], 0);
    case!(does_not_report_package_declarations, "", r##"
package com.example.mypackage

class Test {
    fun method() {
        println("Hello")
    }
}
"##, [], 0);
    case!(does_not_report_strings_containing_dots, "", r##"
class Test {
    fun method() {
        val text = "com.example.MyClass"
        println("Loading from java.util.List")
        val stackTrace = "at com.example.MyClass.method()"
    }
}
"##, [], 0);
    case!(does_not_report_fully_qualified_types_in_string_interpolation, "", r##"
class Test {
    fun method() {
        val list: java.util.ArrayList<String> = java.util.ArrayList()
        val text = "${java.util.ArrayList<String>()}"
    }
}
"##, [], 2);
    case!(does_not_report_class_literals_in_string_interpolation, "", r##"
class Test {
    fun method() {
        val text = "${String::class}"
    }
}
"##, [], 0);
    case!(does_not_report_dot_qualified_expressions_in_string_interpolation, "", r##"
class Test {
    fun method() {
        val text = "${System.currentTimeMillis()}"
    }
}
"##, [], 0);
    case!(reports_constructor_calls_with_fully_qualified_names, "", r##"
class Test {
    fun method() {
        val list = java.util.ArrayList<String>()
        val date = java.time.LocalDate.of(2024, 1, 1)
    }
}
"##, [], 2);
    case!(does_not_report_constructor_calls_with_fully_qualified_names_when_ignored_1, "ignoredFullyQualifiedNames: ['java.time.LocalDate', 'java.util.ArrayList']", r##"
class Test {
    fun method() {
        val list = java.util.ArrayList<String>()
        val date = java.time.LocalDate.of(2024, 1, 1)
    }
}
"##, [], 0);
    case!(does_not_report_constructor_calls_with_fully_qualified_names_when_ignored_2, "ignoredFullyQualifiedNames: ['java.time.*', 'java.util.*']", r##"
class Test {
    fun method() {
        val list = java.util.ArrayList<String>()
        val date = java.time.LocalDate.of(2024, 1, 1)
    }
}
"##, [], 0);
    case!(reports_fully_qualified_names_in_annotations, "", r##"
@kotlin.Deprecated("Use NewClass instead")
class Test {
    @java.lang.SuppressWarnings("unchecked")
    fun method() {}
}
"##, [], 2);
    case!(does_not_report_nested_class_names_without_package, "", r##"
class Outer {
    class Inner
    companion object { const val CONST = 1 }
}

class Test {
    val t: Outer.Inner = Outer.Inner()
    fun method() {
        val const = Outer.CONST
    }
}
"##, [], 0);
    case!(reports_fully_qualified_names_in_inner_class_references, "", r##"
class Test {
    fun method() {
        val entry: java.util.AbstractMap.SimpleEntry<String, Int> = java.util.AbstractMap.SimpleEntry("key", 1)
        val immutableEntry: java.util.AbstractMap.SimpleImmutableEntry<String, Int> = java.util.AbstractMap.SimpleImmutableEntry("key", 2)
    }
}
"##, [], 4);
    case!(does_not_report_when_inner_class_instance_is_created_from_the_outer_class_instance, "", r##"
class Test {
    inner class A
}

fun main(test: Test) {
    val a = Test().A()
    val b = test.A()
}
"##, [], 0);
    message_case!(does_not_report_nested_classes_if_ignored, "ignoredFullyQualifiedNames: ['java.util.AbstractMap.*']", r##"
import java.util.concurrent.ConcurrentHashMap

class Test {
    fun method() {
        val entry: java.util.AbstractMap.SimpleEntry<String, Int> = java.util.AbstractMap.SimpleEntry("key1", 1)
        val key = java.util.AbstractMap.SimpleEntry("key2", 2).key
        val immutableEntry: java.util.AbstractMap.SimpleImmutableEntry<String, Int> = java.util.AbstractMap.SimpleImmutableEntry("key3", 3)
        val map: java.util.AbstractMap<String, Int> = ConcurrentHashMap()
    }
}
"##, [], "Fully qualified class name 'java.util.AbstractMap' can be replaced with an import.", Some((8, 18)));
    // upstream also asserts that no finding is on line 8
    starts_case!(reports_nested_classes_if_only_enclosing_class_is_ignored, "ignoredFullyQualifiedNames: ['java.util.AbstractMap']", r##"
import java.util.concurrent.ConcurrentHashMap

class Test {
    fun method() {
        val entry: java.util.AbstractMap.SimpleEntry<String, Int> = java.util.AbstractMap.SimpleEntry("key1", 1)
        val key = java.util.AbstractMap.SimpleEntry("key2", 2).key
        val immutableEntry: java.util.AbstractMap.SimpleImmutableEntry<String, Int> = java.util.AbstractMap.SimpleImmutableEntry("key3", 3)
        val map: java.util.AbstractMap<String, Int> = ConcurrentHashMap()
    }
}
"##, [], |starts: Vec<(u32, u32)>| starts.len() == 5 && starts.iter().all(|s| s.0 != 8));
    case!(does_not_report_classes_and_nested_classes_if_all_ignored, "ignoredFullyQualifiedNames: ['java.util.**.*', 'java.util.*']", r##"
import java.util.concurrent.ConcurrentHashMap

class Test {
    fun method() {
        val entry: java.util.AbstractMap.SimpleEntry<String, Int> = java.util.AbstractMap.SimpleEntry("key1", 1)
        val key = java.util.AbstractMap.SimpleEntry("key2", 2).key
        val immutableEntry: java.util.AbstractMap.SimpleImmutableEntry<String, Int> = java.util.AbstractMap.SimpleImmutableEntry("key3", 3)
        val map: java.util.AbstractMap<String, Int> = ConcurrentHashMap()
    }
}
"##, [], 0);
    case!(reports_fully_qualified_names_in_class_literals, "", r##"
class Test {
    fun method() {
        val clazz = java.lang.String::class
        val javaClass = java.util.ArrayList::class.java
        val kClass = kotlin.collections.List::class
    }
}
"##, [], 3);
    case!(does_not_report_fully_qualified_names_in_class_literals_when_ignored, "ignoredFullyQualifiedNames: ['java.**.*', 'kotlin.collections.List']", r##"
class Test {
    fun method() {
        val clazz = java.lang.String::class
        val javaClass = java.util.ArrayList::class.java
        val kClass = kotlin.collections.List::class
    }
}
"##, [], 0);
    case!(does_not_report_simple_class_literals, "", r##"
class Test {
    fun method() {
        val clazz = String::class
        val listClass = List::class
    }
}
"##, [], 0);
    case!(does_not_report_nested_class_literals_without_package, "", r##"
class Outer {
    class Inner
}

class Test {
    fun method() {
        val clazz = Outer.Inner::class
    }
}
"##, [], 0);
    case!(reports_fully_qualified_names_in_generic_type_parameters, "", r##"
class Test {
    val map: java.util.HashMap<String, java.lang.Integer> = java.util.HashMap()
    val list: java.util.ArrayList<java.lang.Double> = java.util.ArrayList()
}
"##, [], 6);
    case!(reports_fully_qualified_names_in_extension_function_receivers, "", r##"
fun java.util.List<String>.customExtension(): Int {
    return this.size
}

fun java.lang.StringBuilder.appendTwice(text: String) {
    this.append(text).append(text)
}
"##, [], 2);
    case!(reports_fully_qualified_names_in_when_expression_branches, "", r##"
class Test {
    fun method(obj: Any) {
        when (obj) {
            is java.util.List<*> -> println("list")
            is java.util.Map<*, *> -> println("map")
            is java.lang.String -> println("string")
            else -> println("other")
        }
    }
}
"##, [], 3);
    case!(reports_fully_qualified_names_in_try_catch_blocks, "", r##"
class Test {
    fun method() {
        try {
            // some code
        } catch (e: java.io.IOException) {
            println("IO error")
        } catch (e: java.lang.IllegalArgumentException) {
            println("Illegal argument")
        } catch (e: java.sql.SQLException) {
            println("SQL error")
        }
    }
}
"##, [], 3);
    case!(reports_fully_qualified_names_in_lambda_parameters, "", r##"
class Test {
    fun method() {
        val processor: (java.util.List<String>) -> Unit = { list ->
            println(list.size)
        }

        val transformer: (java.lang.String) -> Int = { str ->
            str.length
        }
    }
}
"##, [], 2);
    case!(reports_fully_qualified_names_in_type_aliases, "", r##"
typealias StringMap = java.util.HashMap<String, String>
typealias Predicate<T> = (T) -> Boolean
typealias DateList = java.util.ArrayList<java.time.LocalDate>
"##, [], 3);
    case!(reports_fully_qualified_names_in_supertype_declarations, "", r##"
class MyList : java.util.ArrayList<String>() {
    // implementation
}

interface MyComparator : java.util.Comparator<String> {
    // implementation
}

class MyException : java.lang.RuntimeException() {
    // implementation
}
"##, [], 3);
    case!(reports_fully_qualified_names_in_function_return_types_with_nullability, "", r##"
class Test {
    fun method1(): java.util.List<String>? = null
    fun method2(): java.lang.String? = null
    fun method3(): java.util.Map<String, Int>? = null
}
"##, [], 3);
    case!(reports_fully_qualified_names_in_object_expressions, "", r##"
class Test {
    fun method() {
        val comparator = object : java.util.Comparator<String> {
            override fun compare(o1: String, o2: String): Int = o1.compareTo(o2)
        }

        val runnable = object : java.lang.Runnable {
            override fun run() {
                println("Running")
            }
        }
    }
}
"##, [], 2);
    case!(reports_fully_qualified_names_in_cast_expressions, "", r##"
class Test {
    fun method(obj: Any) {
        val list = obj as java.util.List<String>
        val map = obj as? java.util.Map<String, Int>
        val string = obj as java.lang.String
    }
}
"##, [], 3);
    case!(reports_kotlin_standard_library_fully_qualified_names, "", r##"
class Test {
    fun method() {
        val list: kotlin.collections.MutableList<String> = kotlin.collections.mutableListOf()
        val map = kotlin.collections.hashMapOf<String, Int>()
        val pair = kotlin.Pair("key", "value")
    }
}
"##, [], 4);
    case!(reports_fully_qualified_function_calls_from_kotlin_io, "", r##"
class Test {
    fun method() {
        kotlin.io.println("Hello")
        kotlin.io.print("World")
    }
}
"##, [], 2);
    case!(reports_fully_qualified_function_calls_from_kotlin_collections, "", r##"
class Test {
    fun method() {
        val list = kotlin.collections.listOf(1, 2, 3)
        val map = kotlin.collections.mapOf("a" to 1)
        val set = kotlin.collections.setOf("x", "y")
    }
}
"##, [], 3);
    case!(reports_fully_qualified_function_calls_from_java_lang_system, "", r##"
class Test {
    fun method() {
        java.lang.System.currentTimeMillis()
        java.lang.System.nanoTime()
        java.lang.System.exit(0)
    }
}
"##, [], 3);
    case!(does_not_report_simple_function_calls_without_full_qualification, "", r##"
class Test {
    fun method() {
        println("Hello")
        print("World")
        listOf(1, 2, 3)
        System.currentTimeMillis()
    }
}
"##, [], 0);
    case!(reports_fully_qualified_kotlin_math_functions, "", r##"
class Test {
    fun method() {
        val max = kotlin.math.max(1, 2)
        val min = kotlin.math.min(3, 4)
        val abs = kotlin.math.abs(-5)
    }
}
"##, [], 3);
    case!(does_not_report_fully_qualified_top_level_function_when_ignored_1, "ignoredFullyQualifiedNames: ['kotlin.io.println']", r##"
class Test {
    fun method() {
        kotlin.io.println("MyString")
    }
}
"##, [], 0);
    case!(does_not_report_fully_qualified_top_level_function_when_ignored_2, "ignoredFullyQualifiedNames: ['kotlin.io.print??']", r##"
class Test {
    fun method() {
        kotlin.io.println("MyString")
    }
}
"##, [], 0);
    case!(does_not_report_fully_qualified_top_level_function_when_ignored_3, "ignoredFullyQualifiedNames: ['kotlin.io.*']", r##"
class Test {
    fun method() {
        kotlin.io.println("MyString")
    }
}
"##, [], 0);
    case!(does_not_report_fully_qualified_top_level_function_when_ignored_4, "ignoredFullyQualifiedNames: ['kotlin.**.*']", r##"
class Test {
    fun method() {
        kotlin.io.println("MyString")
    }
}
"##, [], 0);
    case!(does_not_report_fully_qualified_top_level_property_when_ignored, "ignoredFullyQualifiedNames: ['kotlin.io.*']", r##"
class Test {
    fun method() {
        val size = kotlin.io.DEFAULT_BUFFER_SIZE
    }
}
"##, [], 0);
    case!(reports_fully_qualified_names_in_vararg_parameters, "", r##"
class Test {
    fun method(vararg items: java.util.concurrent.Future<String>) {
        println(items.size)
    }

    fun process(vararg values: java.lang.Number) {
        println(values.size)
    }
}
"##, [], 2);
    case!(reports_fully_qualified_names_in_secondary_constructor_parameters, "", r##"
class Test {
    constructor(list: java.util.List<String>)
    constructor(map: java.util.Map<String, Int>, set: java.util.Set<String>)
}
"##, [], 3);
    case!(reports_fully_qualified_names_in_callable_reference_types, "", r##"
class Test {
    fun method() {
        val factory: () -> java.util.ArrayList<String> = ::ArrayList
        val supplier: java.util.function.Supplier<String> = java.util.function.Supplier { "test" }
    }
}
"##, [], 3);
    case!(reports_fully_qualified_access_to_companion_object_properties, "", r##"
class Test {
    fun method() {
        val month = java.util.Calendar.JANUARY
        val field = java.lang.Integer.MAX_VALUE
    }
}
"##, [], 2);
    case!(does_not_report_simple_companion_object_access, "", r##"
object MyConstants {
    const val VALUE = 42
}

class Test {
    fun method() {
        val v = MyConstants.VALUE
    }
}
"##, [], 0);
    case!(does_not_report_static_property_access_when_ignored_1, "ignoredFullyQualifiedNames: ['java.util.Calendar']", r##"
class Test {
    val month = java.util.Calendar.JANUARY
}
"##, [], 0);
    case!(does_not_report_static_property_access_when_ignored_2, "ignoredFullyQualifiedNames: ['java.util.*']", r##"
class Test {
    val month = java.util.Calendar.JANUARY
}
"##, [], 0);
    case!(does_not_report_static_property_access_when_ignored_3, "ignoredFullyQualifiedNames: ['java.**.?alendar']", r##"
class Test {
    val month = java.util.Calendar.JANUARY
}
"##, [], 0);
    case!(does_not_report_static_property_access_when_ignored_4, "ignoredFullyQualifiedNames: ['java.**.*']", r##"
class Test {
    val month = java.util.Calendar.JANUARY
}
"##, [], 0);
    case!(does_not_report_types_with_invalid_identifier_characters, "", r##"
object `some-invalid` {
    object foo {
        class Bar
    }
}

class Test {
    fun method() {
        val x = `some-invalid`.foo.Bar()
    }
}
"##, [], 0);
    case!(does_not_report_all_uppercase_path_segments, "", r##"
class Outer {
    class Inner {
        class Nested
    }
}

class Test {
    val x: Outer.Inner.Nested = Outer.Inner.Nested()
}
"##, [], 0);
    case!(does_not_report_single_segment_paths, "", r##"
class Test {
    fun method() {
        val x = String.format("test")
    }
}
"##, [], 0);
    case!(does_not_report_expressions_starting_with_numbers, "", r##"
class Test {
    fun method(): Int {
        return 123.toString().length
    }
}
"##, [], 0);
    case!(reports_calls_on_package_paths_ending_with_lowercase_identifier, "", r##"
package foo.bar
object baz {
    fun doSomething() {}
}

class Test {
    fun method() {
        foo.bar.baz.doSomething()
    }
}
"##, [], 1);
    case!(reports_function_calls_from_unknown_packages, "", r##"
package mycompany.utils
object helper {
    fun doSomething() {}
}

class Test {
    fun method() {
        mycompany.utils.helper.doSomething()
    }
}
"##, [], 1);
    case!(reports_property_access_without_method_call, "", r##"
package foo
object bar {
    val value = 42
}

class Test {
    fun method() {
        val x = foo.bar.value
    }
}
"##, [], 1);
    case!(does_not_report_function_calls_with_pascalcase_fields, "", r##"
class Foo {
    val PascalCase: String = "test"
}

fun main() {
    val foo = Foo()
    println(foo.PascalCase.substring(1))
}
"##, [], 0);
    case!(does_not_report_method_chains_on_local_variables, "", r##"
class Test {
    fun method() {
        val list = mutableListOf<String>()
        list.add("item").also { println(it) }
    }
}
"##, [], 0);
    case!(does_not_report_method_calls_on_instances, "", r##"
class Test {
    fun method() {
        val obj = Object()
        obj.hashCode()
        obj.toString()
    }
}
"##, [], 0);
    case!(reports_single_segment_package_qualified_calls, "", r##"
class Test {
    fun method() {
        kotlin.run { println("test") }
    }
}
"##, [], 1);
    case!(handles_expressions_with_empty_function_names_gracefully, "", r##"
class Test {
    fun method() {
        val x = java.lang.String()
    }
}
"##, [], 1);
    case!(does_not_report_when_shadowed_by_nested_type, "", r##"
sealed interface Foo<T> {
    data object Any : Foo<kotlin.Any>
}
"##, [], 0);
    case!(does_not_report_when_shadowed_by_enclosing_class_member, "", r##"
class Container {
    class String
    fun doSomething(): kotlin.String = "done"
}
"##, [], 0);
    case!(does_not_report_when_shadowed_by_enclosing_type_parameter, "", r##"
sealed interface Foo<Any> {
    data object Bar : Foo<kotlin.Any>
}
"##, [], 0);
    case!(does_not_report_class_literal_when_shadowed, "", r##"
class Container {
    class String
    fun check() {
        println(kotlin.String::class)
    }
}
"##, [], 0);
    case!(does_not_report_static_call_when_shadowed, "", r##"
class Container {
    class System
    fun check() {
        java.lang.System.currentTimeMillis()
    }
}
"##, [], 0);
    case!(does_not_report_function_call_when_shadowed, "", r##"
class Container {
    fun println(msg: Any) {}
    fun check() {
        kotlin.io.println("Hello")
    }
}
"##, [], 0);
    case!(reports_when_there_is_no_name_collision, "", r##"
sealed interface Foo<T> {
    data object Bar : Foo<kotlin.Any>
}
"##, [], 1);
    case!(does_not_report_annotation_call_when_shadowed, "", r##"
package foo

import foo.bar1.Foo

@foo.bar2.Foo
object Bar : Foo
"##, [r##"
package foo.bar1
interface Foo
"##, r##"
package foo.bar2
annotation class Foo
"##], 0);
    case!(does_not_report_annotation_call_when_shadowed_2, "", r##"
package foo

import foo.bar2.Foo

@Foo
object Bar : foo.bar1.Foo
"##, [r##"
package foo.bar1
interface Foo
"##, r##"
package foo.bar2
annotation class Foo
"##], 0);
    case!(does_not_report_when_there_is_another_import, "", r##"
import foo.bar1.Foo

fun main() {
    Foo()
    foo.bar2.Foo(
        foo.bar2.Foo.Color("dark")
    )
    foo.bar2.Foo(
        foo.bar2.Foo.Color.white
    )
}  
"##, [r##"
package foo.bar1
fun Foo() {}
"##, r##"
package foo.bar2
data class Foo(
    val color: Color
) {
    class Color(name: String) {
        companion object {
            val white = Color("white")
        }
    }    
}
"##], 0);
    case!(does_not_report_deeply_nested_type_when_a_top_level_outer_class_name_is_claimed, "", r##"
import foo.bar1.Outer

fun main() {
    foo.bar2.Outer.Middle.Leaf()
}
"##, [r##"
package foo.bar1
class Outer
"##, r##"
package foo.bar2
class Outer {
    class Middle {
        class Leaf
    }
}
"##], 0);
    case!(does_not_report_when_class_property_named_kotlin_calls_a_stdlib_extension, "", r##"
class Foo

class Test {
    val kotlin = Foo()

    fun method() {
        kotlin.run { println("hello") }
    }
}
"##, [], 0);
    case!(does_not_report_when_local_variable_named_kotlin_calls_a_stdlib_extension, "", r##"
class Foo

fun method() {
    val kotlin = Foo()
    kotlin.run { println("hello") }
}
"##, [], 0);
    case!(does_not_report_when_function_parameter_named_kotlin_calls_a_member_method, "", r##"
class GradleConventionsKotlin {
    fun configure() = Unit
}

fun setup(kotlin: GradleConventionsKotlin) {
    kotlin.configure()
}
"##, [], 0);
    case!(does_not_duplicate_reports_for_nested_qualified_types, "", r##"
class Test {
    fun method(): java.util.Map.Entry<String, Int>? = null
}
"##, [], 1);
    message_case!(reports_the_full_type_not_the_qualifier_part, "", r##"
class Test {
    val entry: java.util.AbstractMap.SimpleEntry<String, String> = TODO()
}
"##, [], "Fully qualified class name 'java.util.AbstractMap.SimpleEntry' can be replaced with an import.", None);
    message_case!(ignores_only_configured_fully_qualified_names, "ignoredFullyQualifiedNames: ['java.lang.*']", r##"
class Test {
    fun method(obj: Any) {
        val list = obj as java.util.List<String>
        val date = java.lang.Integer.MAX_VALUE
        val str = java.lang.String::class
    }
}
"##, [], "Fully qualified class name 'java.util.List' can be replaced with an import.", None);
    message_case!(does_not_ignore_parent_packages_when_only_a_subpackage_is_ignored, "ignoredFullyQualifiedNames: ['java.util.concurrent.*']", r##"
class Test {
    fun method(obj: Any) {
        val list = obj as java.util.List<String>
        val second = java.util.concurrent.TimeUnit.SECONDS
    }
}
"##, [], "Fully qualified class name 'java.util.List' can be replaced with an import.", None);
    case!(does_not_ignore_subpackages_when_only_a_parent_package_is_ignored, "ignoredFullyQualifiedNames: ['java.nio.*']", r##"
class Test {
    val charset = java.nio.charset.StandardCharsets.UTF_8
}
"##, [], 1);
    message_case!(does_not_ignore_other_classes_in_a_package_when_a_single_class_is_ignored, "ignoredFullyQualifiedNames: ['java.lang.Integer']", r##"
class Test {
    fun method() {
        val date = java.lang.Integer.MAX_VALUE
        val str = java.lang.String::class
    }
}
"##, [], "Fully qualified class reference 'java.lang.String' can be replaced with an import.", None);
}
