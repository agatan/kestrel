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

fn callable(p: &MemoryProject, package: &str, name: &str) -> ktrs_sema::symbols::CallableSymbol {
    let mut out = ktrs_resolve::providers::Callables::new();
    p.resolver.top_level_callables(SessionId(0), ktrs_sema::name::FqName::parse(package), ktrs_sema::name::Name::new(name), &mut out);
    out[0]
}

#[test]
fn types_phase_signatures_and_sealed() {
    let Some(p) = project(vec![module(
        "m",
        &[(
            "a.kt",
            "package a\nsealed class S { class X : S(); object Y : S() }\nclass Z : S()\n\
             typealias M<V> = Map<String, V>\nclass Outer<T> { inner class In }\n\
             fun <T : Comparable<T>> f(vararg xs: Int, vararg ys: T, g: String.(Int) -> Unit, m: M<Int>?): Outer<String>.In = TODO()\n\
             val <R> R.p: suspend (R) -> R? get() = TODO()\n",
        )],
        &[],
    )]) else {
        return;
    };
    let d = diags(&p);
    assert!(d.is_empty(), "{d:#?}");
    let s = class(&p, 0, "a/S");
    let inheritors: Vec<String> = s.data().sealed_inheritors.get().unwrap().iter().map(|c| c.as_string()).collect();
    assert_eq!(inheritors, vec!["a/S.X", "a/S.Y", "a/Z"]);
    let f = callable(&p, "a", "f").data();
    let sig = f.signature.get().unwrap();
    let params: Vec<String> = sig.value_parameters.iter().map(|v| render_type(v.ty)).collect();
    assert_eq!(params[0], "kotlin.IntArray");
    assert_eq!(params[1], "kotlin.Array<out T>");
    assert_eq!(params[2], "kotlin.Function2<kotlin.String, kotlin.Int, kotlin.Unit>");
    assert!(sig.value_parameters[2].ty.attrs().flags & ktrs_sema::types::attr_flags::EXTENSION_FUNCTION_TYPE != 0);
    // Type alias expanded with the abbreviation kept.
    let m = sig.value_parameters[3].ty;
    assert_eq!(render_type(m.attrs().abbreviation.unwrap()), "a.M<kotlin.Int>?");
    assert_eq!(m.class_id().unwrap().as_string(), "kotlin/collections/Map");
    assert_eq!(render_type(*f.return_type.get().unwrap()), "a.Outer.In<kotlin.String>");
    let bound = f.type_parameters[0].bounds();
    assert_eq!(render_type(bound[0]), "kotlin.Comparable<T>");
    let prop = callable(&p, "a", "p").data();
    assert_eq!(render_type(prop.signature.get().unwrap().receiver.unwrap()), "R");
    assert_eq!(render_type(*prop.return_type.get().unwrap()), "kotlin.coroutines.SuspendFunction1<R, R?>");
}

/// Cyclic hierarchies spread over files resolved from many threads must neither deadlock nor
/// depend on scheduling.
#[test]
fn parallel_cycles_are_deterministic() {
    let mut files = Vec::new();
    for i in 0..64 {
        let next = (i + 1) % 64;
        files.push((format!("f{i}.kt"), format!("package a\nopen class C{i} : C{next}() {{ open class N : C{i}.N2() ; open class N2 : N() }}\n")));
    }
    let refs: Vec<(&str, &str)> = files.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
    let mut results = Vec::new();
    for _ in 0..4 {
        let Some(p) = project(vec![module("m", &refs, &[])]) else { return };
        ktrs_resolve::phases::run_header_phases(&p.resolver);
        let d: Vec<String> = p.resolver.sink.take_sorted().iter().map(|d| format!("{:?} {:?} {}", d.file, d.source.node, d.factory)).collect();
        results.push(d);
    }
    assert!(results[0].len() >= 64 * 3, "{}", results[0].len());
    assert!(results.iter().all(|r| *r == results[0]));
}
