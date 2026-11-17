//! Self-written regressions for diagnostic message texts: every diagnostic of a sample, rendered
//! as `ktrs check` prints it, against the output of kotlinc 2.4.21 for the same files
//! (`KOTLINC_GRADLE_STYLE=1 scripts/kotlinc.sh 2.4.21 <files>`, directories stripped from the
//! paths): the default messages of `FirErrorsDefaultMessages` and the FIR symbol and type
//! renderers of their arguments.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// `w: <file>:<line>:<column> <message>` lines of all diagnostics of the Kotlin files, sorted by
/// file and position (Java files are sources of the module).
fn rendered(files: &[(&str, &str)]) -> String {
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files: files.iter().map(|(n, t)| (n.to_string(), t.to_string())).collect(),
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        // The JDK: kotlin-stdlib's aliases (`StringBuilder`) expand to its classes.
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let kotlin: Vec<&(&str, &str)> = files.iter().filter(|(n, _)| n.ends_with(".kt")).collect();
    let settings = DiagnosticSettings::default();
    let ids: Vec<FileId> = (0..kotlin.len()).map(|i| FileId::new(i as u32)).collect();
    let diagnostics = check_files(project.phase, &|f| &project.trees[f.idx()], &ids, &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect());
    let mut lines: Vec<(usize, (u32, u32), String)> = diagnostics
        .iter()
        .filter_map(|d| {
            let file = d.file.idx();
            let (start, end) = d.range(&project.trees[file])?;
            let (name, text) = kotlin[file];
            let before = &text[..start as usize];
            let line = before.matches('\n').count() + 1;
            let col = before.len() - before.rfind('\n').map(|p| p + 1).unwrap_or(0) + 1;
            let prefix = if d.severity == Severity::Error { "e" } else { "w" };
            Some((file, (start, end), format!("{prefix}: {name}:{line}:{col} {}", messages::render_or_raw(d.factory, &d.args))))
        })
        .collect();
    lines.sort_by_key(|(file, range, _)| (*file, *range));
    lines.into_iter().map(|(_, _, l)| l).collect::<Vec<_>>().join("\n")
}

fn assert_messages(files: &[(&str, &str)], expected: &str) {
    let actual = rendered(files);
    let expected = expected.trim_end_matches('\n');
    if actual != expected {
        let a: Vec<&str> = actual.lines().collect();
        let e: Vec<&str> = expected.lines().collect();
        let first = a.iter().zip(&e).position(|(x, y)| x != y).unwrap_or(a.len().min(e.len()));
        panic!("messages differ from line {}:\n  actual:   {:?}\n  expected: {:?}\nfull output:\n{actual}", first + 1, a.get(first), e.get(first));
    }
}

#[test]
fn deprecations_render_the_referenced_symbol() {
    let sample = r#"package sample

@Deprecated("use fresh")
fun old(x: Int): Int = x

@Deprecated("generic", ReplaceWith("fresh(items)"))
fun <T : Comparable<T>> pick(vararg items: T, fallback: T? = null): T? = fallback

@Deprecated("ext")
fun String.shout(times: Int = 1, block: (String) -> Unit = {}): String = this

@Deprecated("nullable fn")
fun configure(action: (StringBuilder.() -> Unit)? = null) {}

@Deprecated("suspend")
suspend fun later(): Unit {}

@Deprecated("prop")
val answer: Int = 42

@Deprecated("mutable")
var counter: MutableList<String> = mutableListOf()

@Deprecated("class")
class Legacy(val v: Int) {
    @Deprecated("secondary")
    constructor() : this(0)

    inner class Inner<T>(val t: T)

    companion object {
        @Deprecated("member")
        fun make(): Legacy = Legacy(1)
    }
}

class Box<T>(val value: T) {
    @Deprecated("box member")
    fun get(): T = value
}

@Deprecated("object")
object Registry

@Deprecated("iface")
interface Plugin

enum class Color { RED, @Deprecated("no green") GREEN }

@Deprecated("alias")
typealias Names = List<String>

data class Point private constructor(val x: Int)

open class Base {
    @Deprecated("base")
    open fun legacy() {}
}

class Derived : Base() {
    override fun legacy() {}
}

fun use(legacy: Legacy, box: Box<String>, any: Any, names: Names) {
    old(1)
    pick(1, 2)
    "a".shout()
    configure()
    answer
    counter
    Legacy()
    Legacy.make()
    legacy.Inner("x")
    box.get()
    Registry
    Color.GREEN
    val s: String = ""
    s is String
    any is Plugin
}

fun `a%b`() {}
"#;
    // The `@ExposedCopyVisibility` line of the data class message ends with a space upstream.
    assert_messages(
        &[("sample.kt", sample)],
        r#"w: sample.kt:33:21 'class Legacy : Any' is deprecated. class.
w: sample.kt:33:30 'constructor(v: Int): Legacy' is deprecated. class.
w: sample.kt:53:18 Non-public primary constructor is exposed via the generated 'copy()' method of the 'data' class.

The generated 'copy()' will change its visibility in future releases.

To suppress the warning do one of the following:
- Annotate the data class with the '@ConsistentCopyVisibility' annotation.
- Use the '-Xconsistent-data-class-copy-visibility' compiler flag.
- Annotate the data class with the '@ExposedCopyVisibility' annotation 
  (Discouraged, but can be used to keep binary compatibility).

To learn more, see the documentation of the '@ConsistentCopyVisibility' and '@ExposedCopyVisibility' annotations.

This will become an error in language version 2.5. See https://youtrack.jetbrains.com/issue/KT-11914.
w: sample.kt:61:18 This declaration overrides a deprecated member but is not marked as deprecated itself. Add the '@Deprecated' annotation or suppress the diagnostic.
w: sample.kt:64:17 'class Legacy : Any' is deprecated. class.
w: sample.kt:64:60 'typealias Names = List<String>' is deprecated. alias.
w: sample.kt:65:5 'fun old(x: Int): Int' is deprecated. use fresh.
w: sample.kt:66:5 'fun <T : Comparable<T>> pick(vararg items: T, fallback: T? = ...): T?' is deprecated. generic.
w: sample.kt:67:9 'fun String.shout(times: Int = ..., block: (String) -> Unit = ...): String' is deprecated. ext.
w: sample.kt:68:5 'fun configure(action: (StringBuilder.() -> Unit)? = ...): Unit' is deprecated. nullable fn.
w: sample.kt:69:5 'val answer: Int' is deprecated. prop.
w: sample.kt:70:5 'var counter: MutableList<String>' is deprecated. mutable.
w: sample.kt:71:5 'constructor(): Legacy' is deprecated. class.
w: sample.kt:72:5 'class Legacy : Any' is deprecated. class.
w: sample.kt:72:12 'fun make(): Legacy' is deprecated. member.
w: sample.kt:74:9 'fun get(): String' is deprecated. box member.
w: sample.kt:75:5 'object Registry : Any' is deprecated. object.
w: sample.kt:75:5 Expression is unused.
w: sample.kt:76:11 'enum entry GREEN: Color' is deprecated. no green.
w: sample.kt:78:5 Check for instance is always 'true'.
w: sample.kt:79:12 'interface Plugin : Any' is deprecated. iface.
w: sample.kt:82:5 Name contains character(s) that can cause problems on Windows: %
"#,
    );
}

#[test]
fn errors_render_symbols_types_and_candidates() {
    let sample = r#"package errors

interface Shape {
    fun area(): Double
    val name: String
}

class Square : Shape

open class Base {
    open fun f(x: Int): Int = x
}

class Derived : Base() {
    override fun f(x: Int): String = ""
    override fun g() {}
}

fun over(a: Int) {}
fun over(a: Long) {}

fun conflict(a: Int) {}
fun conflict(b: Int) {}

fun <T : Comparable<T>> pick(a: T, b: T): T = a

fun take(n: Int, s: String) {}

class Box<T>(val t: T)

fun use(s: String?, list: List<Int>) {
    take("x", 1)
    take(1)
    s.length
    list.missing
    undefinedName()
    over("x")
    pick(1, "a")
    val b: Box<Int, Int>? = null
}
"#;
    assert_messages(
        &[("errors.kt", sample)],
        r#"e: errors.kt:8:1 Class 'Square' is not abstract and does not implement abstract members:
fun area(): Double
val name: String
e: errors.kt:15:29 Return type of 'fun f(x: Int): String' is not a subtype of the return type of the overridden member 'fun f(x: Int): Int' defined in 'errors.Base'.
e: errors.kt:16:5 'g' overrides nothing.
e: errors.kt:22:1 Conflicting overloads:
fun conflict(b: Int): Unit
e: errors.kt:23:1 Conflicting overloads:
fun conflict(a: Int): Unit
e: errors.kt:32:10 Argument type mismatch: actual type is 'String', but 'Int' was expected.
e: errors.kt:32:15 Argument type mismatch: actual type is 'Int', but 'String' was expected.
e: errors.kt:33:5 No value passed for parameter 's'.
e: errors.kt:34:6 Only safe (?.) or non-null asserted (!!.) calls are allowed on a nullable receiver of type 'String?'.
e: errors.kt:35:10 Unresolved reference 'missing' on receiver of type 'List<Int>'.
e: errors.kt:36:5 Unresolved reference 'undefinedName'.
e: errors.kt:37:10 Argument type mismatch: actual type is 'String', but 'Int' was expected.
e: errors.kt:38:13 Argument type mismatch: actual type is 'String', but 'Int' was expected.
e: errors.kt:39:15 One type argument expected for 'class Box<T> : Any'.
"#,
    );
}
