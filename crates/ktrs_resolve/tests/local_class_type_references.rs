//! Self-written regressions for type references to local classes: nested classes of a local
//! class through its name (`resolveLocalClassChain`), a local class in its own supertype list
//! (`class Node : Comparable<Node>`), and the loop of `class Base : Base()` (CYCLIC_INHERITANCE_HIERARCHY,
//! a stack overflow before). kotlinc 2.4.21 positions and messages.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

/// The errors of `a.kt` (the first file) as (line, column, message).
fn errors(files: &[(&str, &str)]) -> Vec<(usize, usize, String)> {
    let source = files[0].1;
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files: files.iter().map(|(name, text)| (name.to_string(), text.to_string())).collect(),
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &[stdlib_jar().expect("kotlin-stdlib required"), jdk_image().expect("JDK required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings::default();
    let mut errors: Vec<(usize, usize, String)> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.into_iter().map(|(d, _)| d).collect())
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            let (start, _) = d.range(&project.trees[0]).expect("diagnostic position");
            let line_start = source[..start as usize].rfind('\n').map_or(0, |i| i + 1);
            (source[..start as usize].matches('\n').count() + 1, start as usize - line_start + 1, messages::render_or_raw(d.factory, &d.args))
        })
        .collect();
    errors.sort();
    errors
}

#[test]
fn local_class_type_references() {
    let source = r#"package p

interface Self<E>
open class Base

fun chains() {
    open class A {
        inner class B {
            inner class C
        }
        class N
    }
    val b: A.B = A().B()
    val n: A.N = A.N()
    fun A.B.make(): A.B.C = C()
    b.make()
    n.hashCode()
}

fun selfReferences() {
    class Node(val next: Node?) : Comparable<Node> {
        override fun compareTo(other: Node): Int = 0
    }
    class Cell : Self<Cell>
    Node(null).compareTo(Node(null))
    val c: Self<Cell> = Cell()
    c.hashCode()
}

fun loops() {
    class Before : Base()
    open class Base : Base()
    Before().hashCode()
}
"#;
    assert_eq!(errors(&[("a.kt", source)]), vec![
        (11, 9, "'Class' is prohibited here.".into()),
        (32, 23, "Cycle in supertypes and/or containing declarations detected.".into()),
    ]);
}
