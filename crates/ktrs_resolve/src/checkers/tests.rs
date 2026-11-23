//! Checker tests over header-resolved snippets (declarations and type refs; bodies are not
//! resolved here).

use ktrs_sema::symbols::SessionId;

use crate::harness::{build, stdlib_jar, MemoryModule, MemoryProject};
use crate::session::LanguageVersionSettings;

use super::context::NoBodies;
use super::factory::DiagnosticSettings;
use super::registry::Checkers;
use super::{check_file, finish_file, FileInput};

/// Runs the header phases and the JVM checkers on `text`; diagnostics as
/// `FACTORY@start..end "text"(args)` lines, sorted by position.
pub fn check(text: &str) -> Vec<String> {
    check_with(text, &DiagnosticSettings::default())
}

/// The default language version (that of the ported compiler).
fn language_settings() -> LanguageVersionSettings {
    LanguageVersionSettings::default()
}

fn project(text: &str) -> MemoryProject {
    project_with(text, &[])
}

/// `test.kt` (file 0) and `extra` source files (e.g. Java) of one module.
fn project_with(text: &str, extra: &[(&str, &str)]) -> MemoryProject {
    // The JDK is always on a JVM compilation's classpath: without it, `kotlin.String` misses its
    // supertype `java.io.Serializable` (MISSING_DEPENDENCY_SUPERCLASS, as kotlinc `-no-jdk`).
    let mut classpath: Vec<_> = stdlib_jar().into_iter().collect();
    classpath.extend(crate::harness::jdk_image());
    let mut files = vec![("test.kt".to_string(), text.to_string())];
    files.extend(extra.iter().map(|(n, t)| (n.to_string(), t.to_string())));
    build(
        &[MemoryModule {
            name: "main".into(),
            files,
            dependencies: vec![],
            friends: vec![],
            language: language_settings(),
        }],
        &classpath,
    )
}

fn render(text: &str, tree: &ktrs_syntax::SyntaxTree, diagnostics: Vec<crate::diagnostics::Diagnostic>) -> Vec<String> {
    let mut out: Vec<(u32, String)> = diagnostics
        .into_iter()
        .filter_map(|d| {
            let (s, e) = d.range(tree)?;
            let args = if d.args.is_empty() { String::new() } else { format!("({})", d.args.join("; ")) };
            Some((s, format!("{}@{s}..{e} {:?}{args}", d.factory, &text[s as usize..e as usize])))
        })
        .collect();
    out.sort();
    out.into_iter().map(|(_, s)| s).collect()
}

/// Header phases only (no body resolution).
pub fn check_with(text: &str, settings: &DiagnosticSettings) -> Vec<String> {
    let p = project(text);
    let header: Vec<_> = p.run_header_phases().into_iter().map(|(d, _)| d).collect();
    let input = FileInput { r: &p.resolver, session: SessionId(0), file_idx: 0, tree: &p.trees[0], bodies: &NoBodies, settings };
    let mut all = check_file(&input, Checkers::jvm());
    all.extend(header);
    render(text, &p.trees[0], finish_file(&input, all))
}

/// All phases through BODY_RESOLVE, then the checkers; only diagnostics named in `only` (all
/// when empty).
pub fn check_resolved(text: &str, only: &[&str]) -> Vec<String> {
    check_resolved_with(text, &[], only)
}

/// [`check_resolved`] with `extra` source files next to `test.kt`.
pub fn check_resolved_with(text: &str, extra: &[(&str, &str)], only: &[&str]) -> Vec<String> {
    check_resolved_with_settings(text, extra, only, DiagnosticSettings::default())
}

/// [`check_resolved_with`] with explicit diagnostic settings.
pub fn check_resolved_with_settings(text: &str, extra: &[(&str, &str)], only: &[&str], settings: DiagnosticSettings) -> Vec<String> {
    let p = project_with(text, extra).resolve_all();
    let r = p.phase.r;
    let bodies = super::context::PhaseBodies { phase: p.phase, file: ktrs_sema::hir::FileId::new(0) };
    let input = FileInput { r, session: SessionId(0), file_idx: 0, tree: &p.trees[0], bodies: &bodies, settings: &settings };
    let mut all = check_file(&input, Checkers::jvm());
    all.extend(p.diagnostics.into_iter().map(|(d, _)| d));
    let all = finish_file(&input, all).into_iter().filter(|d| only.is_empty() || only.contains(&d.factory)).collect();
    render(text, &p.trees[0], all)
}

/// `lib` (module 0) and `app` (module 1, depending on `lib`): diagnostics of `app`.
fn check_two_modules(lib: &str, app: &str, only: &[&str]) -> Vec<String> {
    let classpath: Vec<_> = stdlib_jar().into_iter().collect();
    let module = |name: &str, text: &str, dependencies: Vec<usize>| MemoryModule {
        name: name.into(),
        files: vec![(format!("{name}.kt"), text.to_string())],
        dependencies,
        friends: vec![],
        language: language_settings(),
    };
    let p = build(&[module("lib", lib, vec![]), module("app", app, vec![0])], &classpath).resolve_all();
    let settings = DiagnosticSettings::default();
    let file = ktrs_sema::hir::FileId::new(1);
    let bodies = super::context::PhaseBodies { phase: p.phase, file };
    let input = FileInput { r: p.phase.r, session: SessionId(1), file_idx: 0, tree: &p.trees[1], bodies: &bodies, settings: &settings };
    let mut all = check_file(&input, Checkers::jvm());
    all.extend(p.diagnostics.into_iter().map(|(d, _)| d).filter(|d| d.file == file));
    let all = finish_file(&input, all).into_iter().filter(|d| only.is_empty() || only.contains(&d.factory)).collect();
    render(app, &p.trees[1], all)
}

fn names(v: &[String]) -> Vec<&str> {
    v.iter().map(|s| s.split('@').next().unwrap()).collect()
}

#[test]
fn modifiers() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check("private public fun f() {}\nabstract open class A\nopen interface I\nclass B { lateinit lateinit var x: String }\nenum fun g() {}\n");
    assert_eq!(
        d,
        vec![
            r#"INCOMPATIBLE_MODIFIERS@0..7 "private"(private; public)"#,
            r#"INCOMPATIBLE_MODIFIERS@8..14 "public"(public; private)"#,
            r#"REDUNDANT_MODIFIER@35..39 "open"(open; abstract)"#,
            r#"REDUNDANT_MODIFIER_FOR_TARGET@48..52 "open"(open; interface)"#,
            r#"REPEATED_MODIFIER@84..92 "lateinit"(lateinit)"#,
            r#"WRONG_MODIFIER_TARGET@109..113 "enum"(enum; top level function)"#,
        ],
        "{d:#?}"
    );
}

#[test]
fn modifier_targets_and_parents() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check("inner class A\nclass B { inner class C; override val x = 1 }\nobject O { protected fun f() {} }\nfun h(vararg val x: Int) {}\n");
    // kotlinc 2.4.21 also reports the `val` (FirFunctionParameterChecker).
    assert_eq!(names(&d), vec!["WRONG_MODIFIER_CONTAINING_DECLARATION", "WRONG_MODIFIER_CONTAINING_DECLARATION", "VAL_OR_VAR_ON_FUN_PARAMETER"], "{d:#?}");
}

#[test]
fn redundant_nullable_and_final_bound() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check("fun f(x: String??): List<Int??>? = null\nfun <T : String> g(t: T) = t\ntypealias N = String?\nval n: N? = null\n");
    assert_eq!(
        d,
        vec![
            r#"REDUNDANT_NULLABLE@16..17 "?""#,
            r#"REDUNDANT_NULLABLE@29..30 "?""#,
            r#"FINAL_UPPER_BOUND@49..55 "String"(String)"#,
            r#"REDUNDANT_NULLABLE@99..100 "?""#,
        ],
        "{d:#?}"
    );
}

#[test]
fn suppression_and_warning_levels() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check("@Suppress(\"REDUNDANT_NULLABLE\") fun f(x: String??) {}\n@Suppress(\"warnings\") fun g(x: Int??) {}\nfun h(x: Int??) {}\n");
    assert_eq!(names(&d), vec!["REDUNDANT_NULLABLE"], "{d:#?}");
    let mut s = DiagnosticSettings::default();
    s.warning_levels.insert("REDUNDANT_NULLABLE".into(), ktrs_project::WarningLevel::Disabled);
    assert!(check_with("fun h(x: Int??) {}\n", &s).is_empty());
    let d = check("@file:Suppress(\"REDUNDANT_NULLABLE\")\nfun h(x: Int??) {}\n@Suppress(\"UNRESOLVED_REFERENCE\") fun u(x: Unknown) {}\n");
    assert_eq!(names(&d), vec!["ERROR_SUPPRESSION"], "{d:#?}");
}

#[test]
fn nullability_and_casts() {
    if stdlib_jar().is_none() {
        return;
    }
    let only = &["USELESS_CAST", "UNNECESSARY_SAFE_CALL", "UNNECESSARY_NOT_NULL_ASSERTION", "USELESS_ELVIS", "USELESS_ELVIS_RIGHT_IS_NULL", "SENSELESS_COMPARISON", "CAST_NEVER_SUCCEEDS", "USELESS_IS_CHECK", "IMPOSSIBLE_IS_CHECK_ERROR", "UNCHECKED_CAST"];
    let d = check_resolved(
        "fun f(s: String, n: String?, a: Any, b: Any) {\n    val x = s as String\n    s?.length\n    s!!\n    val y = s ?: \"\"\n    val z = n ?: null\n    if (s == null) {}\n    a as Int\n    s is String\n    b as List<String>\n}\n",
        only,
    );
    assert_eq!(
        d,
        vec![
            r#"USELESS_CAST@61..70 "as String""#,
            r#"UNNECESSARY_SAFE_CALL@76..78 "?."(String)"#,
            r#"UNNECESSARY_NOT_NULL_ASSERTION@90..92 "!!"(String)"#,
            r#"USELESS_ELVIS@107..112 "?: \"\""(String)"#,
            r#"USELESS_ELVIS_RIGHT_IS_NULL@127..134 "?: null""#,
            r#"SENSELESS_COMPARISON@143..152 "s == null"(false)"#,
            r#"USELESS_IS_CHECK@174..185 "s is String"(true)"#,
            r#"UNCHECKED_CAST@192..207 "as List<String>"(Any; List<String>)"#,
        ],
        "{d:#?}"
    );
}

#[test]
fn type_mismatches_and_when() {
    if stdlib_jar().is_none() {
        return;
    }
    let only = &["INITIALIZER_TYPE_MISMATCH", "RETURN_TYPE_MISMATCH", "ASSIGNMENT_TYPE_MISMATCH", "NULL_FOR_NONNULL_TYPE", "NO_ELSE_IN_WHEN", "REDUNDANT_ELSE_IN_WHEN", "INVALID_IF_AS_EXPRESSION"];
    let d = check_resolved(
        "enum class E { A, B }\nfun f(e: E): Int {\n    val x: String = 1\n    var y = 1\n    y = \"\"\n    val n: String = null\n    val w = when (e) { E.A -> 1 }\n    val v = when (e) { E.A -> 1; E.B -> 2; else -> 3 }\n    return \"s\"\n}\n",
        only,
    );
    assert_eq!(
        d,
        vec![
            r#"INITIALIZER_TYPE_MISMATCH@59..60 "="(String; Int)"#,
            r#"ASSIGNMENT_TYPE_MISMATCH@83..84 "="(Int; String)"#,
            r#"NULL_FOR_NONNULL_TYPE@108..112 "null"(String)"#,
            r#"NO_ELSE_IN_WHEN@125..129 "when"(the 'B' branch or an 'else' branch; )"#,
            r#"REDUNDANT_ELSE_IN_WHEN@190..194 "else""#,
            r#"RETURN_TYPE_MISMATCH@213..216 "\"s\""(Int; String)"#,
        ],
        "{d:#?}"
    );
}

#[test]
fn conflicts() {
    if stdlib_jar().is_none() {
        return;
    }
    let only = &["CONFLICTING_OVERLOADS", "REDECLARATION", "CLASSIFIER_REDECLARATION"];
    let d = check_resolved(
        "fun f(x: Int) {}\nfun f(y: Int) {}\nfun f(x: String) {}\nfun <T> g(x: T) {}\nfun g(x: Any?) {}\nval p = 1\nval p = 2\nclass C { fun m() {}; fun m() {}; val q = 1; val q = 2 }\nfun h(a: Int, a: Int) {}\n",
        only,
    );
    assert_eq!(
        d,
        vec![
            r#"CONFLICTING_OVERLOADS@0..13 "fun f(x: Int)"(
fun f(y: Int): Unit)"#,
            r#"CONFLICTING_OVERLOADS@17..30 "fun f(y: Int)"(
fun f(x: Int): Unit)"#,
            r#"REDECLARATION@95..96 "p"(
val p: Int)"#,
            r#"REDECLARATION@105..106 "p"(
val p: Int)"#,
            r#"CONFLICTING_OVERLOADS@121..128 "fun m()"(
fun m(): Unit)"#,
            r#"CONFLICTING_OVERLOADS@133..140 "fun m()"(
fun m(): Unit)"#,
            r#"REDECLARATION@149..150 "q"(
val q: Int)"#,
            r#"REDECLARATION@160..161 "q"(
val q: Int)"#,
            r#"REDECLARATION@174..175 "a"(
a: Int
a: Int)"#,
            r#"REDECLARATION@182..183 "a"(
a: Int
a: Int)"#,
        ],
        "{d:#?}"
    );
}

#[test]
fn main_functions_of_different_files_do_not_conflict() {
    if stdlib_jar().is_none() {
        return;
    }
    let only = &["CONFLICTING_OVERLOADS"];
    let d = check_resolved_with(
        "fun main() {}\nfun helper(x: Int) {}\n",
        &[("other.kt", "fun main() {}\nfun helper(y: Int) {}\n"), ("third.kt", "fun main(args: Array<String>) {}\n")],
        only,
    );
    assert_eq!(d, vec![r#"CONFLICTING_OVERLOADS@14..32 "fun helper(x: Int)"(
fun helper(y: Int): Unit)"#], "{d:#?}");
    // A `main` that is not an entry point (receiver, non-Unit, other parameter types) conflicts.
    let d = check_resolved_with("fun main(): Int = 1\n", &[("other.kt", "fun main(): Int = 2\n")], only);
    assert_eq!(names(&d), vec!["CONFLICTING_OVERLOADS"], "{d:#?}");
}

#[test]
fn bare_return_coerces_last_lambda_expression_to_unit() {
    if stdlib_jar().is_none() {
        return;
    }
    // `lambdaWithExplicitEmptyReturns`: T = Unit, not the common supertype of Unit and Int.
    let d = check_resolved(
        "fun <T> run2(block: () -> T): T = block()\nfun f(ids: List<Int>) { run2 { if (ids.isEmpty()) return@run2; 1 } }\nfun g(ids: List<Int>): Int = run2 { if (ids.isEmpty()) return@run2 0; 1 }\nfun h(ids: List<Int>) { run2 { val first = ids.firstOrNull() ?: run { return@run2 }; first + 1 } }\n",
        &["RETURN_TYPE_MISMATCH", "ARGUMENT_TYPE_MISMATCH"],
    );
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn qualified_super_of_generic_supertype_without_arguments() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "interface Adaptor<A, B, C> { fun delete(ids: List<A>): Int = ids.size }\ninterface Other { fun delete(ids: List<String>): Int = 0 }\nclass Repo : Adaptor<String, Int, Long>, Other {\n    override fun delete(ids: List<String>): Int = super<Adaptor>.delete(ids) + super<Other>.delete(ids)\n}\n",
        &[],
    );
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn data_flow_based_exhaustiveness_of_nested_when() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "enum class S { A, B, C }\nclass X(val s: S) {\n    fun f(): Int = when (s) {\n        S.C -> 3\n        else -> when (s) { S.A -> 1; S.B -> 2 }\n    }\n    fun g(t: S): Int {\n        if (t == S.A) return 0\n        return when (t) { S.B -> 2; S.C -> 3 }\n    }\n}\n",
        &["NO_ELSE_IN_WHEN"],
    );
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn nested_classifier_of_java_supertype_in_anonymous_object() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved_with(
        "fun make(): Call<String> = object : Forwarding<String>() {\n    override fun start(listener: Listener<String>) {}\n}\nclass Named : Forwarding<String>() {\n    override fun start(listener: Listener<String>) {}\n}\n",
        &[
            ("Call.java", "public abstract class Call<T> { public abstract static class Listener<T> {} public abstract void start(Listener<T> listener); }"),
            ("Forwarding.java", "public abstract class Forwarding<T> extends Call<T> { }"),
        ],
        &[],
    );
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn no_smart_cast_on_generic_member_property_of_other_module() {
    if stdlib_jar().is_none() {
        return;
    }
    // `originalOrSelf()`: the substitution override `Paged<Int>.token` belongs to the library module.
    let lib = "package lib\nclass Paged<out T>(val entry: T, val token: String?)\n";
    let app = "import lib.Paged\nfun f(p: Paged<Int>): Int {\n    if (p.token == null) return 0\n    return p.token!!.length\n}\n";
    let d = check_two_modules(lib, app, &["UNNECESSARY_NOT_NULL_ASSERTION", "SMARTCAST_IMPOSSIBLE"]);
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn interface_delegation_implements_members() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "interface Repo { fun save(x: Int): Int; fun list(): List<Int> }\nclass Impl : Repo { override fun save(x: Int) = x; override fun list() = listOf(1) }\nfun wrap(delegate: Repo): Repo = object : Repo by delegate {\n    override fun save(x: Int) = delegate.save(x) + 1\n}\nclass Named(d: Repo) : Repo by d\n",
        &["ABSTRACT_MEMBER_NOT_IMPLEMENTED", "ABSTRACT_CLASS_MEMBER_NOT_IMPLEMENTED"],
    );
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn data_flow_based_exhaustiveness_after_merged_branches() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "enum class S { A, B, C }\nfun m(t: S): Int {\n    if (t != S.A && t != S.B) throw IllegalStateException()\n    return when (t) { S.A -> 10; S.B -> 20 }\n}\nfun n(t: S): Int {\n    if (t == S.A || t == S.B) { } else return 0\n    return when (t) { S.A -> 10; S.B -> 20 }\n}\nfun h(t: S): Int {\n    val first = when (t) { S.A -> 1; S.B -> 2; else -> error(\"no\") }\n    val second = when (t) { S.A -> 10; S.B -> 20 }\n    return first + second\n}\nfun k(t: S): Int {\n    val first = if (t == S.A) 1 else if (t == S.B) 2 else throw IllegalStateException()\n    return first + when (t) { S.A -> 10; S.B -> 20 }\n}\n",
        &["NO_ELSE_IN_WHEN"],
    );
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn extension_receiver_nested_classes_are_not_qualifier_roots() {
    if stdlib_jar().is_none() {
        return;
    }
    // `resolveRootPartOfQualifier` uses `createCurrentScopeList()`: the nested `Proto.Kind` of the
    // extension receiver's class is not in scope; `Kind` is the top-level class.
    let d = check_resolved(
        "enum class Kind { A; companion object { fun from(x: Int): Kind = A } }\nclass Proto { enum class Kind { X } }\nfun Proto.convert(): Kind = Kind.from(1)\n",
        &[],
    );
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn private_classifier_of_companion_is_visible_in_owner() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "class Rule {\n    fun pairs(): Int {\n        val list = mutableListOf<Pair<Info, Int>>()\n        list.add(Info(1) to 2)\n        return list.size\n    }\n    companion object {\n        private data class Info(val n: Int)\n    }\n}\n",
        &[],
    );
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn contract_smart_cast_on_lambda_parameter_sets_lambda_return_type() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "import kotlin.contracts.*\n@OptIn(ExperimentalContracts::class)\nfun verifyNotNull(value: Any?, message: () -> String) { contract { returns() implies (value != null) }; if (value == null) error(message()) }\nclass Row(a: String?, b: String?) {\n    val code = (a ?: b).let { ret ->\n        verifyNotNull(ret) { \"missing\" }\n        ret\n    }\n    fun row(): List<String> = listOf(code, \"x\")\n}\n",
        &[],
    );
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn is_check_on_when_subject_after_contract_smart_cast() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "sealed interface Task { object Waiting : Task; object Received : Task }\nfun revert(task: Task): Int {\n    require(task is Task.Received)\n    return when (task) {\n        is Task.Received -> 1\n        is Task.Waiting -> error(\"unreachable\")\n    }\n}\n",
        &["IMPOSSIBLE_IS_CHECK_WARNING", "IMPOSSIBLE_IS_CHECK", "USELESS_IS_CHECK"],
    );
    assert_eq!(names(&d), vec!["USELESS_IS_CHECK", "IMPOSSIBLE_IS_CHECK_WARNING"], "{d:#?}");
    // Compilers before 2.4 report the smart-cast-based impossible check as USELESS_IS_CHECK.
    let settings = DiagnosticSettings { compiler_version: Some((2, 3, 0)), ..DiagnosticSettings::default() };
    let text = "sealed interface Task { object Waiting : Task; object Received : Task }\nfun revert(task: Task): Int {\n    require(task is Task.Received)\n    return when (task) {\n        is Task.Received -> 1\n        is Task.Waiting -> error(\"unreachable\")\n    }\n}\n";
    let d = check_resolved_with_settings(text, &[], &["IMPOSSIBLE_IS_CHECK_WARNING", "IMPOSSIBLE_IS_CHECK", "USELESS_IS_CHECK"], settings);
    assert_eq!(names(&d), vec!["USELESS_IS_CHECK", "USELESS_IS_CHECK"], "{d:#?}");
}

#[test]
fn opt_in_on_member_of_anonymous_object() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "@RequiresOptIn(level = RequiresOptIn.Level.ERROR)\nannotation class Internal\ninterface Channel { @Internal val buffer: Int }\nabstract class Content { abstract fun write(channel: Channel): Int }\nfun wrap(): Content = object : Content() {\n    @OptIn(Internal::class)\n    override fun write(channel: Channel): Int = channel.buffer\n}\nclass Named : Content() {\n    @OptIn(Internal::class)\n    override fun write(channel: Channel): Int = channel.buffer\n}\n",
        &["OPT_IN_USAGE_ERROR", "OPT_IN_USAGE"],
    );
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn override_of_deprecated_member() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "interface I { @Deprecated(\"old\") fun f(); fun g() }\ninterface J { fun g() }\nclass A : I, J {\n    override fun f() {}\n    override fun g() {}\n}\nclass B : I, J {\n    @Deprecated(\"also\") override fun f() {}\n    override fun g() {}\n}\n",
        &["OVERRIDE_DEPRECATION"],
    );
    assert_eq!(names(&d), vec!["OVERRIDE_DEPRECATION"], "{d:#?}");
}

#[test]
fn deprecated_imports() {
    if stdlib_jar().is_none() {
        return;
    }
    // Default language version (NoDeprecationOnImportStatements): only the outer class of a
    // nested import is reported on the import; top-level classes on their use sites.
    let d = check_resolved_with(
        "import lib.Old\nimport lib.Outer.Inner\nfun f(o: Old, i: Inner) {}\n",
        &[("lib.kt", "package lib\n@Deprecated(\"old\") class Old\n@Deprecated(\"outer\") class Outer { class Inner }\n")],
        &["DEPRECATION"],
    );
    assert_eq!(names(&d), vec!["DEPRECATION", "DEPRECATION"], "{d:#?}");
}

#[test]
fn deprecated_object_used_as_qualifier() {
    if stdlib_jar().is_none() { return; }
    let d = check_resolved("@Deprecated(\"old\") object O { val c = 1; operator fun get(i: Int) = i }\nfun f(m: MutableMap<Int, Int>): Int { m[O.c] = 2; return O.c + O[1] }\n", &["DEPRECATION"]);
    assert_eq!(d.len(), 3, "{d:#?}");
}

#[test]
fn deprecated_data_class_property_generated_members_are_not_reported() {
    if stdlib_jar().is_none() { return; }
    let d = check_resolved("data class D(@Deprecated(\"old\") val a: Int = 0, val b: Int)\nfun f(d: D) = d.copy(b = 1)\n", &["DEPRECATION"]);
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn deprecated_delegated_property_does_not_report_its_own_accessors() {
    if stdlib_jar().is_none() { return; }
    let d = check_resolved("class C { @Deprecated(\"old\") val p by lazy { 1 }\n @Deprecated(\"old\") var q by mutableMapOf<String, Int>() }\nfun f(c: C) = c.p\n", &["DEPRECATION"]);
    assert_eq!(d.len(), 1, "{d:#?}");
}

#[test]
fn assignment_to_deprecated_property() {
    if stdlib_jar().is_none() { return; }
    let d = check_resolved("@Deprecated(\"old\") var p = 1\nfun f() { p = 2 }\n", &["DEPRECATION"]);
    assert_eq!(names(&d), vec!["DEPRECATION"], "{d:#?}");
}

#[test]
fn data_class_non_public_constructor() {
    if stdlib_jar().is_none() { return; }
    let d = check_resolved(
        "data class A internal constructor(val x: Int)\ndata class B(val x: Int)\n@ConsistentCopyVisibility data class C private constructor(val x: Int)\nclass D private constructor(val x: Int)\n",
        &["DATA_CLASS_COPY_VISIBILITY_WILL_BE_CHANGED_WARNING", "DATA_CLASS_COPY_VISIBILITY_WILL_BE_CHANGED_ERROR"],
    );
    assert_eq!(d.len(), 1, "{d:#?}");
    assert!(d[0].starts_with("DATA_CLASS_COPY_VISIBILITY_WILL_BE_CHANGED_WARNING@13..21"), "{d:#?}");
}

#[test]
fn deprecated_enum_entries_of_other_modules_are_not_reported() {
    if stdlib_jar().is_none() { return; }
    let lib = "enum class E { A, @Deprecated(\"old\") B }\n@Deprecated(\"old\") fun old() = 1\nfun same() = E.B\n";
    let d = check_two_modules(lib, "fun f() = E.B\nfun g() = old()\n", &["DEPRECATION"]);
    assert_eq!(d.len(), 1, "{d:#?}");
    assert!(d[0].contains("old"), "{d:#?}");
}

#[test]
fn data_flow_based_exhaustiveness_with_sealed_siblings() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "sealed interface S { object A : S; object B : S; class C : S }\nfun m(t: S): Int {\n    if (t != S.A && t != S.B) throw IllegalStateException()\n    return when (t) { S.A -> 10; S.B -> 20 }\n}\nfun k(t: S): Int {\n    val first = if (t == S.A) 1 else if (t == S.B) 2 else throw IllegalStateException()\n    return first + when (t) { S.A -> 10; S.B -> 20 }\n}\nfun i(t: S): Int {\n    if (t !is S.A && t !is S.B) throw IllegalStateException()\n    return when (t) { S.A -> 10; S.B -> 20 }\n}\n",
        &["NO_ELSE_IN_WHEN"],
    );
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn overrides_and_parameter_names() {
    if stdlib_jar().is_none() {
        return;
    }
    let only = &["PARAMETER_NAME_CHANGED_ON_OVERRIDE", "NOTHING_TO_OVERRIDE", "OVERRIDING_FINAL_MEMBER", "VIRTUAL_MEMBER_HIDDEN"];
    let d = check_resolved(
        "open class A { open fun f(x: Int) {}; fun g() {}; open fun h() {} }\nclass B : A() { override fun f(y: Int) {}; override fun g() {}; fun h() {}; override fun k() {} }\n",
        only,
    );
    assert_eq!(
        d,
        vec![
            r#"PARAMETER_NAME_CHANGED_ON_OVERRIDE@99..100 "y"(A; x)"#,
            r#"OVERRIDING_FINAL_MEMBER@111..119 "override"(g; A)"#,
            r#"VIRTUAL_MEMBER_HIDDEN@136..137 "h"(h; A)"#,
            r#"NOTHING_TO_OVERRIDE@144..152 "override"(k; )"#,
        ],
        "{d:#?}"
    );
}

#[test]
fn redundant_conversion() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved("fun f(s: String, i: Int, n: Int?) { s.toString(); i.toInt(); i.toLong(); n?.toInt(); 1.toInt() }\n", &["REDUNDANT_CALL_OF_CONVERSION_METHOD"]);
    assert_eq!(d.len(), 3, "{d:#?}");
}

#[test]
fn data_class_copy() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved("data class D private constructor(val x: Int) { fun m() = copy(x = 1) }\nfun f(d: D) = d.copy(x = 2)\n", &["DATA_CLASS_INVISIBLE_COPY_USAGE_WARNING", "DATA_CLASS_INVISIBLE_COPY_USAGE_ERROR"]);
    assert_eq!(d.len(), 1, "{d:#?}");
}

#[test]
fn upper_bounds() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved("class B<T : Number>\nfun f(b: B<String>, c: List<B<Any>>, a: Any) { a is B<String> }\nfun <T : B<String>> g() {}\n", &[]);
    let d: Vec<_> = d.into_iter().filter(|x| x.starts_with("UPPER")).collect();
    assert_eq!(d.len(), 4, "{d:#?}");
}

#[test]
fn deprecations() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "@Deprecated(\"use g\", ReplaceWith(\"g()\")) fun f() {}\n@Deprecated(\"no\", level = DeprecationLevel.ERROR) class C\nfun g() { f(); C() }\nfun h(c: C) {}\n",
        &["DEPRECATION", "DEPRECATION_ERROR"],
    );
    assert_eq!(
        d,
        vec![
            r#"DEPRECATION@120..121 "f"(fun f(): Unit;  use g.)"#,
            r#"DEPRECATION_ERROR@125..126 "C"(constructor(): C;  no.)"#,
            r#"DEPRECATION_ERROR@140..141 "C"(class C : Any;  no.)"#,
        ],
        "{d:#?}"
    );
}

#[test]
fn opt_in() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "@RequiresOptIn annotation class Exp\n@Exp fun f() {}\nfun g() { f() }\n@OptIn(Exp::class) fun h() { f() }\n@Exp fun k() { f() }\n",
        &["OPT_IN_USAGE", "OPT_IN_USAGE_ERROR"],
    );
    assert_eq!(d.len(), 1, "{d:#?}");
}

#[test]
fn not_implemented() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "interface I { fun f() }\nabstract class A { abstract fun g() }\nclass C : A(), I\nabstract class D : I\nclass E : I { override fun f() {} }\n",
        &["ABSTRACT_MEMBER_NOT_IMPLEMENTED", "ABSTRACT_CLASS_MEMBER_NOT_IMPLEMENTED"],
    );
    assert_eq!(d.len(), 2, "{d:#?}");
}

#[test]
fn exposed_visibility() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "private class P\ninternal class I\nclass Out { private class N; protected class Pr; fun leak(n: N) {} }\nfun f(p: P) {}\nfun g(): I = I()\nval v: List<P> = listOf()\nopen class Base : Comparable<P> { override fun compareTo(other: P) = 0 }\nclass Sub(val p: P)\ninternal fun ok(p: I) {}\nprivate fun ok2(p: P) {}\nfun P.ext() {}\nclass D : Out.Pr()\n",
        &["EXPOSED_PARAMETER_TYPE", "EXPOSED_FUNCTION_RETURN_TYPE", "EXPOSED_PROPERTY_TYPE", "EXPOSED_SUPER_CLASS", "EXPOSED_SUPER_INTERFACE", "EXPOSED_PROPERTY_TYPE_IN_CONSTRUCTOR_ERROR", "EXPOSED_RECEIVER_TYPE"],
    );
    // `Base : Comparable<P>` is not checked (a class with an interface supertype); `val p: P`
    // reports the parameter only.
    assert_eq!(d.len(), 8, "{d:#?}");
}

#[test]
fn exposed_visibility_of_approximated_local_types() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved("fun foo() = run {\n    class A\n    A()\n}\nfun bar() = object {}\nclass My<T>(val value: T)\nfun invalid1() = run {\n    class Local\n    My(Local())\n}\n", &["EXPOSED_FUNCTION_RETURN_TYPE"]);
    // Local types in public implicit return types are approximated away.
    assert!(d.is_empty(), "{d:#?}");
}

#[test]
fn java_nullability_keeps_collection_mutability_flexible() {
    if stdlib_jar().is_none() {
        return;
    }
    // A JSR-305 (warning level) not-null `java.util.List<String>` parameter has the type
    // `(Mutable)List<String!>!` with `MutableList<String!>` for warnings on its lower bound; the
    // expected type for comparison stays flexible in mutability, so `List<String>` matches.
    use ktrs_sema::standard::standard_class_ids;
    use ktrs_sema::types::{Projection, TypeId};
    let p = project("");
    let env = p.resolver.env(SessionId(0));
    let c = ktrs_sema::typesystem::TypeContext::new(&env);
    let ids = standard_class_ids();
    let string = TypeId::class(ids.string, ktrs_sema::types::Args::new(), false);
    let flexible_string = c.cone_flexible_or_simple_type(string, c.with_nullability(string, true), true);
    let list = |class, nullable| TypeId::class(class, std::iter::once(Projection::Invariant(flexible_string)).collect::<ktrs_sema::types::Args>(), nullable);
    let parameter = c.cone_flexible_or_simple_type(list(ids.mutable_list, false), list(ids.list, true), false);
    let for_warnings = list(ids.mutable_list, false);
    let expected = super::expression::java_nullability::recombine(c, parameter, for_warnings);
    let actual = TypeId::class(ids.list, std::iter::once(Projection::Invariant(string)).collect::<ktrs_sema::types::Args>(), false);
    assert!(ktrs_sema::typesystem::AbstractTypeChecker::is_subtype_of_ctx(c, actual, expected, true), "{expected:?}");
    assert!(!expected.is_marked_nullable());
}

#[test]
fn wrong_annotation_target() {
    if stdlib_jar().is_none() {
        return;
    }
    let d = check_resolved(
        "@Target(AnnotationTarget.CLASS) annotation class OnClass\n@OnClass fun f() {}\n@OnClass class C\n@Deprecated(\"\") fun g() {}\nclass D(@OnClass val x: Int)\n",
        &["WRONG_ANNOTATION_TARGET"],
    );
    assert_eq!(d.len(), 2, "{d:#?}");
}

#[test]
fn local_class_members_use_implicit_types_of_later_functions() {
    if stdlib_jar().is_none() {
        return;
    }
    let body = "val someString = \"123\"\n    private fun foo(): Unit = with(someString) { bar(true)?.let { it.length } }\n    private fun bar(arg: Boolean) = with(someString) { if (arg) this else null }\n";
    for text in [format!("val x = object {{\n    {body}}}\n"), format!("fun h() {{ class L {{\n    {body}}} }}\n"), format!("fun h() {{ val x = object {{\n    {body}}} }}\n")] {
        let d = check_resolved_with(&text, &[], &[]);
        assert!(d.is_empty(), "{text}\n{d:#?}");
    }
}

#[test]
fn empty_intersection_at_resolution_makes_the_candidate_inapplicable() {
    if stdlib_jar().is_none() {
        return;
    }
    // kotlinc 2.4.21 with `-language-version 2.5` too: NONE_APPLICABLE, no warning on a chosen candidate.
    let text = "class W<T>\ninfix fun <T : Comparable<T>, S : T?> W<in S>.ge(t: T) {}\ninfix fun <T : Comparable<T>, S : T?> W<in S>.ge(o: W<in S>) {}\nfun f(w: W<Long>, n: Int) { w ge n }\n";
    let d = check_resolved(text, &[]);
    assert_eq!(names(&d), vec!["NONE_APPLICABLE"], "{d:#?}");
}

#[test]
fn no_ambiguity_for_error_typed_arguments() {
    if stdlib_jar().is_none() {
        return;
    }
    // kotlinc 2.3.21 reports only the unresolved reference (containsErrorTypeForSuppressingAmbiguityError).
    let d = check_resolved("fun f(a: Int): Int {\n    val c = undefinedThing + 1\n    return a + c\n}\n", &[]);
    assert_eq!(names(&d), vec!["UNRESOLVED_REFERENCE"], "{d:#?}");
}
