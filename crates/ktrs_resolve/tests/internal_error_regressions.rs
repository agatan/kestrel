//! Self-written regressions for crashes found by the conformance suites (`CRASH` lines of their
//! reports): each case must resolve and check without a panic, an internal error of a file or a
//! stack overflow, and report what kotlinc reports.

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;
use ktrs_sema::typesystem::env::LanguageVersion;

/// Modules as (name, dependencies, files); the factories reported in all files, sorted.
fn factories(modules: &[(&str, &[usize], &[(&str, &str)])]) -> Vec<&'static str> {
    factories_with(LanguageVersionSettings::default(), modules)
}

fn factories_in(language_version: LanguageVersion, modules: &[(&str, &[usize], &[(&str, &str)])]) -> Vec<&'static str> {
    factories_with(LanguageVersionSettings { language_version, ..LanguageVersionSettings::default() }, modules)
}

fn factories_with(language: LanguageVersionSettings, modules: &[(&str, &[usize], &[(&str, &str)])]) -> Vec<&'static str> {
    let modules: Vec<MemoryModule> = modules
        .iter()
        .map(|(name, deps, files)| MemoryModule {
            name: name.to_string(),
            files: files.iter().map(|(n, t)| (n.to_string(), t.to_string())).collect(),
            dependencies: deps.to_vec(),
            friends: vec![],
            language: language.clone(),
        })
        .collect();
    let stdlib = stdlib_jar().expect("kotlin-stdlib required");
    // Header phases recurse on the calling thread (body resolution runs on big-stack threads).
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let project = build(&modules, &[stdlib]).resolve_all();
            assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
            let files: Vec<FileId> = (0..project.trees.len() as u32).map(FileId::new).collect();
            let settings = DiagnosticSettings::default();
            let mut found: Vec<&'static str> = check_files(
                project.phase,
                &|f| &project.trees[f.idx()],
                &files,
                &|_| &settings,
                project.diagnostics.into_iter().map(|(d, _)| d).collect(),
            )
            .into_iter()
            .map(|d| d.factory)
            .collect();
            found.sort();
            found
        })
        .expect("spawn")
        .join()
        .expect("resolution panicked")
}

/// A source interface replaces the dependency's interface of the same name, and the dependency's
/// supertype of it closes a cycle (`classpathSubstitution/cyclicSupertype.kt`): a stack overflow.
#[test]
fn cyclic_supertype_through_a_substituted_dependency_class() {
    let found = factories(&[
        ("dependency", &[], &[("dependency.kt", "interface ToSubstitute\n\ninterface Intermediate : ToSubstitute\n")]),
        ("main", &[0], &[("main.kt", "interface ToSubstitute : Intermediate\n\ninterface Main : ToSubstitute\n")]),
    ]);
    assert_eq!(found, ["CYCLIC_INHERITANCE_HIERARCHY"]);
}

/// A nested class of an anonymous object extends a sibling declared after it
/// (`objectInnerClass.kt`): the sibling's supertypes were asked before they were resolved.
#[test]
fn local_class_extends_a_sibling_declared_later() {
    let found = factories(&[(
        "main",
        &[],
        &[(
            "main.kt",
            "interface A\nclass B\n\nval case1 = object : A {\n    inner class Child(property: B) : Base(property) {\n        fun foo() { baseFun(); property }\n    }\n    open inner class Base(val property: B) {\n        fun baseFun() {}\n    }\n    fun use() = Child(B()).property\n}\n",
        )],
    )]);
    assert_eq!(found, Vec::<&str>::new());
}

/// A loop through a containing declaration between local classes (`breakLoopsBug4.kt`, KT-71966).
#[test]
fn local_supertype_loop_through_a_containing_class() {
    let found = factories(&[(
        "main",
        &[],
        &[(
            "main.kt",
            "fun foo() {\n    open class Local {\n        open inner class A : C() {\n            abstract inner class Inner\n        }\n\n        abstract inner class C : A.Inner()\n    }\n}\n",
        )],
    )]);
    assert_eq!(found, ["CYCLIC_INHERITANCE_HIERARCHY", "CYCLIC_INHERITANCE_HIERARCHY", "INNER_CLASS_CONSTRUCTOR_NO_RECEIVER"]);
}

/// A lambda in a call in an annotation argument (`lambdaInCallInAnnotation.latestLV.kt`): its
/// control flow graph was asked for but never built. (Under 2.4, kotlinc 2.4.21 itself fails on
/// this file: `lambdaInCallInAnnotation.fail`.) Open: under 2.5 kotlinc analyzes the lambda during
/// the partial completion of `listOf` (CallCompletionRefinementsFor25), ktrs does not.
#[test]
#[ignore = "open: lambda of a partially completed call in an annotation argument is never analyzed"]
fn lambda_in_a_call_in_an_annotation_argument() {
    let found = factories_in(
        LanguageVersion::KOTLIN_2_5,
        &[("main", &[], &[("main.kt", "annotation class Anno(val x: String)\n\n@Anno(x = listOf({ it }))\nfun method() {\n}\n")])],
    );
    assert_eq!(found, ["ANNOTATION_ARGUMENT_MUST_BE_CONST", "ARGUMENT_TYPE_MISMATCH", "CANNOT_INFER_PARAMETER_TYPE", "UNRESOLVED_REFERENCE"]);
}

/// A contract of a property getter used from another file and module
/// (`contracts/dsl/accessorsAllowedInK2MultiModule.kt`): the getter's raw body was read after its
/// file released it; the getter with a context parameter then lost the smart cast of its
/// contract (its context argument was not recorded on the access).
#[test]
fn contract_of_a_property_getter_used_from_other_files() {
    let mut language = LanguageVersionSettings::default();
    language.explicit_features.insert("AllowContractsOnPropertyAccessors".into(), true);
    language.explicit_features.insert("ContextParameters".into(), true);
    let declaration = "@file:OptIn(kotlin.contracts.ExperimentalContracts::class)\nimport kotlin.contracts.*\n\nsealed class Status {\n    class Ok : Status()\n    class Error(val message: String) : Status()\n}\n\nval Status.isError: Boolean\n    get() {\n        contract { returns(true) implies (this@isError is Status.Error) }\n        return this is Status.Error\n    }\n\ncontext(s: Status)\nval isContextError: Boolean\n    get() {\n        contract { returns(true) implies (s is Status.Error) }\n        return s is Status.Error\n    }\n";
    let usage = "fun testFromTheSameModule(status: Status) {\n    if (status.isError) {\n        status.message\n    }\n}\n\ncontext(status: Status)\nfun testWithContext() {\n    if (isContextError) {\n        status.message\n    }\n}\n";
    let other = "fun testFromOtherModule(status: Status) {\n    if (status.isError) {\n        status.message\n    }\n}\n\ncontext(status: Status)\nfun testWithContext() {\n    if (isContextError) {\n        status.message\n    }\n}\n";
    let found = factories_with(language, &[("m1", &[], &[("declaration.kt", declaration), ("usage.kt", usage)]), ("m2", &[0], &[("other.kt", other)])]);
    assert_eq!(found, Vec::<&str>::new());
}


