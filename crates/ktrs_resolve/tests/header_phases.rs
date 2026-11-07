//! Header phases (IMPORTS, SUPERTYPES, SEALED_CLASS_INHERITORS, TYPES) on small multi-file
//! projects with kotlin-stdlib from the local Gradle cache (tests skip without it).

use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule, MemoryProject};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::name::ClassId;
use ktrs_sema::render::render_type;
use ktrs_sema::symbols::{ClassSymbol, SessionId};

fn module(name: &str, files: &[(&str, &str)], deps: &[usize]) -> MemoryModule {
    MemoryModule {
        name: name.into(),
        files: files.iter().map(|(n, t)| (n.to_string(), t.to_string())).collect(),
        dependencies: deps.to_vec(),
        friends: Vec::new(),
        language: LanguageVersionSettings::default(),
    }
}

fn project(modules: Vec<MemoryModule>) -> Option<MemoryProject> {
    let Some(stdlib) = stdlib_jar() else {
        eprintln!("skip: kotlin-stdlib missing from the gradle cache");
        return None;
    };
    Some(build(&modules, &[stdlib]))
}

fn diags(p: &MemoryProject) -> Vec<String> {
    p.run_header_phases()
        .into_iter()
        .map(|(d, range)| {
            let text = match range {
                Some((s, e)) => p.trees[d.file.idx()].text()[s as usize..e as usize].to_string(),
                None => "<no source>".into(),
            };
            format!("{} {}: {}", p.file_names[d.file.idx()], d.factory, text)
        })
        .collect()
}

fn class(p: &MemoryProject, session: u32, id: &str) -> ClassSymbol {
    p.resolver.class_like(SessionId(session), ClassId::from_string(id)).unwrap_or_else(|| panic!("{id} not found"))
}

fn supertypes(p: &MemoryProject, session: u32, id: &str) -> Vec<String> {
    p.resolver.supertypes(class(p, session, id)).iter().map(|t| render_type(*t)).collect()
}

#[test]
fn supertypes_imports_and_types() {
    let Some(p) = project(vec![module(
        "m",
        &[
            (
                "a.kt",
                "package a\nimport b.Base as B2\nimport b.*\nopen class A<T> : B2<T>(), Comparable<A<T>> { inner class In; class N : Nested() }\n\
                 interface I\nfun <R : CharSequence> A<String>.f(vararg xs: Int, g: suspend String.(Int) -> R?): A<R>.In? = null\n\
                 val p: List<Map.Entry<String, Int>> = TODO()\n",
            ),
            ("b.kt", "package b\nopen class Base<X> { open class Nested }\ntypealias L = List<String>\nclass Impl : L\n"),
        ],
        &[],
    )]) else {
        return;
    };
    let d = diags(&p);
    assert!(d.is_empty(), "{d:#?}");
    assert_eq!(supertypes(&p, 0, "a/A"), vec!["b.Base<T>", "kotlin.Comparable<a.A<T>>"]);
    assert_eq!(supertypes(&p, 0, "a/A.N"), vec!["b.Base.Nested"]);
    assert_eq!(supertypes(&p, 0, "a/I"), vec!["kotlin.Any"]);
    // Type alias supertype expanded in place.
    assert_eq!(supertypes(&p, 0, "b/Impl"), vec!["kotlin.collections.List<kotlin.String>"]);
}

#[test]
fn unresolved_and_cycles() {
    let Some(p) = project(vec![module(
        "m",
        &[(
            "a.kt",
            "package a\nimport foo.Bar\nimport kotlin.collections.Nope\nclass X : Unknown()\nopen class C : D() { open class CC }\nopen class D : C.CC()\n\
             val m: Map<String> = TODO()\nval q: kotlin.Strin = TODO()\n",
        )],
        &[],
    )]) else {
        return;
    };
    let d = diags(&p);
    assert_eq!(
        d,
        vec![
            "a.kt UNRESOLVED_IMPORT: foo",
            "a.kt UNRESOLVED_IMPORT: Nope",
            "a.kt UNRESOLVED_REFERENCE: Unknown",
            "a.kt CYCLIC_INHERITANCE_HIERARCHY: D",
            "a.kt CYCLIC_INHERITANCE_HIERARCHY: C.CC",
            "a.kt WRONG_NUMBER_OF_TYPE_ARGUMENTS: <String>",
            "a.kt UNRESOLVED_REFERENCE: Strin",
        ]
    );
}
