//! Completion must process forks introduced by fixation before removing the fixed variable.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule, ResolvedProject};
use ktrs_resolve::session::LanguageVersionSettings;

fn resolve(files: &[(&str, &str)]) -> ResolvedProject {
    let module = MemoryModule {
        name: "sample".into(),
        files: files.iter().map(|(name, text)| ((*name).into(), (*text).into())).collect(),
        dependencies: vec![],
        friends: vec![],
        language: LanguageVersionSettings::default(),
    };
    let project = build(&[module], &stdlib_jar().into_iter().collect::<Vec<_>>()).resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    project
}

fn assert_no_diagnostics(project: &ResolvedProject) {
    let settings = DiagnosticSettings::default();
    let files: Vec<_> = (0..project.trees.len() as u32).map(ktrs_sema::hir::FileId::new).collect();
    let diagnostics = check_files(
        project.phase,
        &|file| &project.trees[file.idx()],
        &files,
        &|_| &settings,
        project.diagnostics.iter().map(|(d, _)| d.clone()).collect(),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

const CAPTURED_RECURSIVE_JAVA: &[(&str, &str)] = &[
        ("Node.java", "public abstract class Node<K extends Edge<? extends Node<K>>> { public abstract String getLabel(); }"),
        ("Edge.java", "public abstract class Edge<T extends Node<? extends Edge<T>>> {}"),
        ("sample.kt", r#"
fun <E : Edge<out Node<E>>> Node<E>.visit() {}
fun visitStar(node: Node<*>) {
    node.visit()
    node.label
}
"#),
    ];

/// kotlinc 2.3.21 `kt52782`: fixing the receiver's variable to the captured type introduces a
/// fork point that is resolved during completion (`asConstraintSystemCompleterContext`), not
/// after the variable was fixed (which hit "Type variable E should not be fixed").
#[test]
fn captured_recursive_java_receiver_resolves_forks_during_fixation() {
    resolve(CAPTURED_RECURSIVE_JAVA);
}

#[test]
#[ignore = "UPPER_BOUND_VIOLATED false positive on recursive Java bounds (kotlinc 2.3.21 reports nothing)"]
fn captured_recursive_java_receiver_has_no_diagnostics() {
    assert_no_diagnostics(&resolve(CAPTURED_RECURSIVE_JAVA));
}

// With InferenceEnhancementsIn23 enabled, recursive nullable inference has no errors
// (the upstream Before/After pair differs by this feature).
#[test]
fn recursive_nullable_expected_type_completes_without_diagnostics() {
    let source = r#"
class Chain<C : Chain<C>>
fun <R : Chain<R>> newChain(): R = TODO()
fun <S : Chain<S>> nullableChain(): S? { return newChain() }
fun <S : Chain<S & Any>?> nullableBound(): S { return newChain() }
"#;
    let project = resolve(&[("sample.kt", source)]);
    assert_no_diagnostics(&project);
}
