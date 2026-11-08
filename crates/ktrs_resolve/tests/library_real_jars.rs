//! Loads library symbols from real jars of the local Gradle cache and the local JDK image.
//! Every test skips (with a note) when its jars are not present.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ktrs_jvm::{ClasspathOptions, RootCache};
use ktrs_resolve::library::{extras, render, BuiltinsProvider, JvmLibraryProvider, LibraryOptions};
use ktrs_resolve::providers::{Callables, CompositeProvider, SymbolProvider};
use ktrs_sema::hir::ClassKind;
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{
    status_flags as sf, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, ConstValue,
    Origin,
};
use ktrs_sema::types::{attr_flags, Projection, TypeId, TypeKind, Variance};

fn gradle_cache() -> Option<PathBuf> {
    let p = Path::new(&std::env::var_os("HOME")?).join(".gradle/caches/modules-2/files-2.1");
    p.is_dir().then_some(p)
}

/// `group/artifact/version/<hash>/artifact-version.jar`.
fn jar(group: &str, artifact: &str, version: &str) -> Option<PathBuf> {
    let dir = gradle_cache()?.join(group).join(artifact).join(version);
    for hash in std::fs::read_dir(dir).ok()?.flatten() {
        let p = hash.path().join(format!("{artifact}-{version}.jar"));
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn jdk_image() -> Option<PathBuf> {
    let home = std::env::var_os("JAVA_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            let out = std::process::Command::new("/usr/libexec/java_home")
                .output()
                .ok()?;
            Some(PathBuf::from(String::from_utf8(out.stdout).ok()?.trim()))
        })?;
    let p = home.join("lib/modules");
    p.exists().then_some(p)
}

struct Session {
    library: JvmLibraryProvider,
    builtins: BuiltinsProvider,
}

impl Session {
    fn providers(&self) -> CompositeProvider<'_> {
        CompositeProvider {
            providers: vec![&self.library, &self.builtins],
        }
    }
    fn class(&self, id: &str) -> ClassSymbol {
        self.providers()
            .class_like(ClassId::from_string(id))
            .unwrap_or_else(|| panic!("{id} not found: {:?}", self.errors()))
    }
    fn callables(&self, package: &str, name: &str) -> Callables {
        let mut out = Callables::new();
        self.providers()
            .top_level_callables(FqName::parse(package), Name::new(name), &mut out);
        out
    }
    fn errors(&self) -> Vec<String> {
        self.library
            .errors()
            .into_iter()
            .chain(self.builtins.errors())
            .map(|e| e.to_string())
            .collect()
    }
}

fn session(jars: &[Option<PathBuf>]) -> Option<Session> {
    let mut paths = Vec::new();
    for j in jars {
        match j {
            Some(p) => paths.push(p.clone()),
            None => {
                eprintln!("skip: jar missing from the gradle cache");
                return None;
            }
        }
    }
    if let Some(jdk) = jdk_image() {
        paths.push(jdk);
    }
    let cache = RootCache::new(ClasspathOptions::default());
    let cp = Arc::new(cache.classpath(paths));
    let options = LibraryOptions::default();
    Some(Session {
        library: JvmLibraryProvider::new(cp.clone(), options, None),
        builtins: BuiltinsProvider::new(cp, None, options),
    })
}

fn stdlib() -> Option<PathBuf> {
    jar("org.jetbrains.kotlin", "kotlin-stdlib", "2.3.21")
}
fn coroutines() -> Option<PathBuf> {
    jar(
        "org.jetbrains.kotlinx",
        "kotlinx-coroutines-core-jvm",
        "1.11.0",
    )
}

fn members(c: ClassSymbol, name: &str) -> Vec<CallableSymbol> {
    c.data()
        .members
        .get()
        .unwrap()
        .callables
        .get(&Name::new(name))
        .map(|v| v.to_vec())
        .unwrap_or_default()
}

fn ty(t: TypeId) -> String {
    render::render_type(t)
}

#[test]
fn builtin_list_and_provider_order() {
    let Some(s) = session(&[stdlib()]) else {
        return;
    };
    let list = s.class("kotlin/collections/List");
    let d = list.data();
    assert_eq!(d.origin, Origin::BuiltIns);
    assert_eq!(d.like, ClassLikeKind::Class(ClassKind::Interface));
    assert_eq!(d.type_parameters.len(), 1);
    let e = d.type_parameters[0];
    assert_eq!(e.name().as_str(), "E");
    assert_eq!(e.variance(), Variance::Out);
    assert_eq!(
        e.bounds().iter().map(|b| ty(*b)).collect::<Vec<_>>(),
        ["kotlin/Any?"]
    );
    let supertypes: Vec<String> = d.supertypes.get().unwrap().iter().map(|t| ty(*t)).collect();
    assert_eq!(supertypes, ["kotlin/collections/Collection<E>"]);
    let get = members(list, "get");
    assert_eq!(get.len(), 1);
    let sig = get[0].data().signature.get().unwrap();
    assert_eq!(ty(sig.value_parameters[0].ty), "kotlin/Int");
    assert_eq!(ty(*get[0].data().return_type.get().unwrap()), "E");
    // `kotlin.Unit` has a class file in kotlin-stdlib, so the class-file provider wins.
    assert!(matches!(
        s.class("kotlin/Unit").data().origin,
        Origin::Library { .. }
    ));
    let any = s.class("kotlin/Any");
    assert_eq!(any.data().origin, Origin::BuiltIns);
    assert!(any.data().supertypes.get().unwrap().is_empty());
    // JVM deserialization extension: Serializable for String; arrays get Cloneable + clone().
    let string_supertypes: Vec<String> = s
        .class("kotlin/String")
        .data()
        .supertypes
        .get()
        .unwrap()
        .iter()
        .map(|t| ty(*t))
        .collect();
    assert!(
        string_supertypes.contains(&"java/io/Serializable".to_string()),
        "{string_supertypes:?}"
    );
    let int_array = s.class("kotlin/IntArray");
    let st: Vec<String> = int_array
        .data()
        .supertypes
        .get()
        .unwrap()
        .iter()
        .map(|t| ty(*t))
        .collect();
    assert_eq!(
        st,
        ["kotlin/Any", "kotlin/Cloneable", "java/io/Serializable"]
    );
    assert_eq!(members(int_array, "clone").len(), 1);
    let entry = s.class("kotlin/collections/Map.Entry");
    assert_eq!(entry.data().type_parameters.len(), 2);
    assert!(s
        .providers()
        .has_package(FqName::parse("kotlin.collections")));
    assert!(s.providers().has_package(FqName::parse("kotlin")));
    assert!(!s.providers().has_package(FqName::parse("no.such.pkg")));
    assert!(s.errors().is_empty(), "{:?}", s.errors());
}

#[test]
fn list_of_overloads_and_extension_property() {
    let Some(s) = session(&[stdlib()]) else {
        return;
    };
    let list_of = s.callables("kotlin.collections", "listOf");
    let rendered: Vec<String> = list_of
        .iter()
        .map(|c| render::render_callable(*c))
        .collect();
    assert!(list_of.len() >= 3, "{rendered:#?}");
    assert!(list_of.iter().all(|c| c.kind() == CallableKind::Function));
    let vararg = list_of
        .iter()
        .find(|c| {
            c.data()
                .signature
                .get()
                .unwrap()
                .value_parameters
                .first()
                .is_some_and(|p| p.vararg_element.is_some())
        })
        .expect("vararg listOf");
    let p = &vararg.data().signature.get().unwrap().value_parameters[0];
    assert_eq!(ty(p.ty), "kotlin/Array<out T>");
    assert_eq!(ty(p.vararg_element.unwrap()), "T");
    let container = extras::callable_extras(*vararg)
        .unwrap()
        .container
        .as_ref()
        .unwrap();
    assert_eq!(
        container.facade_internal_name.as_deref(),
        Some("kotlin/collections/CollectionsKt")
    );

    let last_index = s.callables("kotlin.collections", "lastIndex");
    let list_receiver = last_index
        .iter()
        .find(|c| {
            ty(c.data().signature.get().unwrap().receiver.unwrap()) == "kotlin/collections/List<T>"
        })
        .unwrap_or_else(|| {
            panic!(
                "{:#?}",
                last_index
                    .iter()
                    .map(|c| render::render_callable(*c))
                    .collect::<Vec<_>>()
            )
        });
    let d = list_receiver.data();
    assert_eq!(d.kind, CallableKind::Property);
    assert_eq!(ty(*d.return_type.get().unwrap()), "kotlin/Int");
    assert!(d.accessors.get().unwrap().getter.is_some());
    assert!(s.errors().is_empty(), "{:?}", s.errors());
}

#[test]
fn typealiases_consts_and_deprecations() {
    let Some(s) = session(&[stdlib(), coroutines()]) else {
        return;
    };
    let array_list = s.class("kotlin/collections/ArrayList");
    assert_eq!(array_list.data().like, ClassLikeKind::TypeAlias);
    assert_eq!(
        ty(*array_list.data().alias_expansion.get().unwrap()),
        "java/util/ArrayList<E>"
    );
    assert_eq!(
        ty(*s
            .class("kotlin/Exception")
            .data()
            .alias_expansion
            .get()
            .unwrap()),
        "java/lang/Exception"
    );

    // Built-in compile-time constant and a JVM `ConstantValue`.
    let max = members(s.class("kotlin/Int.Companion"), "MAX_VALUE");
    assert_eq!(
        max[0].data().constant.get().unwrap().as_deref(),
        Some(&ConstValue::Int(i32::MAX))
    );
    assert!(max[0].data().status.get().unwrap().has(sf::CONST));
    let debug = s.callables("kotlinx.coroutines", "DEBUG_PROPERTY_NAME");
    assert_eq!(
        debug[0].data().constant.get().unwrap().as_deref(),
        Some(&ConstValue::String("kotlinx.coroutines.debug".into()))
    );

    // A deprecated function with message and replaceWith.
    let sum_by = s.callables("kotlin.collections", "sumBy");
    let deprecated = sum_by[0]
        .data()
        .annotations
        .get()
        .unwrap()
        .iter()
        .find(|a| a.class_id == ClassId::from_string("kotlin/Deprecated"))
        .unwrap_or_else(|| panic!("{}", render::render_callable(sum_by[0])))
        .clone();
    assert!(deprecated
        .arguments
        .iter()
        .any(|(n, v)| n.as_str() == "message" && matches!(v, ConstValue::String(_))));
    assert!(deprecated
        .arguments
        .iter()
        .any(|(n, v)| n.as_str() == "replaceWith" && matches!(v, ConstValue::Annotation(_))));
    assert!(s.errors().is_empty(), "{:?}", s.errors());
}

#[test]
fn coroutines_suspend_types_and_enums() {
    let Some(s) = session(&[stdlib(), coroutines()]) else {
        return;
    };
    let scope = s.class("kotlinx/coroutines/CoroutineScope");
    assert_eq!(
        scope.data().like,
        ClassLikeKind::Class(ClassKind::Interface)
    );
    assert!(matches!(scope.data().origin, Origin::Library { .. }));
    let ctx = members(scope, "coroutineContext");
    assert_eq!(
        ty(*ctx[0].data().return_type.get().unwrap()),
        "kotlin/coroutines/CoroutineContext"
    );

    let launch = s.callables("kotlinx.coroutines", "launch");
    let l = launch[0].data();
    let sig = l.signature.get().unwrap();
    assert_eq!(
        ty(sig.receiver.unwrap()),
        "kotlinx/coroutines/CoroutineScope"
    );
    let block = sig.value_parameters.last().unwrap();
    assert_eq!(block.name.as_str(), "block");
    let TypeKind::Class { class, args, .. } = block.ty.kind() else {
        panic!()
    };
    assert_eq!(class.as_string(), "kotlin/coroutines/SuspendFunction1");
    assert_eq!(args.len(), 2);
    assert!(block.ty.attrs().flags & attr_flags::EXTENSION_FUNCTION_TYPE != 0);
    assert!(sig.value_parameters[0].has_default);

    let start = s.class("kotlinx/coroutines/CoroutineStart");
    let m = start.data().members.get().unwrap();
    let entries: Vec<&str> = m.enum_entries.iter().map(|e| e.name().as_str()).collect();
    assert_eq!(entries, ["DEFAULT", "LAZY", "ATOMIC", "UNDISPATCHED"]);
    assert!(start.data().status.get().unwrap().has(sf::HAS_ENUM_ENTRIES));
    assert_eq!(members(start, "values").len(), 1);
    assert_eq!(members(start, "valueOf").len(), 1);
    assert_eq!(members(start, "entries").len(), 1);

    // Built-in enum.
    let level = s.class("kotlin/DeprecationLevel");
    let entries: Vec<&str> = level
        .data()
        .members
        .get()
        .unwrap()
        .enum_entries
        .iter()
        .map(|e| e.name().as_str())
        .collect();
    assert_eq!(entries, ["WARNING", "ERROR", "HIDDEN"]);
    assert!(s.errors().is_empty(), "{:?}", s.errors());
}

#[test]
fn nested_inner_companion_and_sealed() {
    let Some(s) = session(&[
        stdlib(),
        coroutines(),
        jar("io.ktor", "ktor-http-jvm", "3.4.0"),
        jar("io.ktor", "ktor-utils-jvm", "3.4.0"),
    ]) else {
        return;
    };
    let duration = s.class("kotlin/time/Duration");
    assert_eq!(duration.data().companion, Some(Name::new("Companion")));
    let companion = s.class("kotlin/time/Duration.Companion");
    assert!(companion.data().status.get().unwrap().has(sf::COMPANION));
    assert!(duration.data().status.get().unwrap().has(sf::VALUE_CLASS));
    match extras::class_extras(duration)
        .unwrap()
        .value_class
        .as_ref()
        .unwrap()
    {
        extras::ValueClassRepresentation::Inline {
            underlying_property_name,
            underlying_type,
        } => {
            assert_eq!(underlying_property_name.as_str(), "rawValue");
            assert_eq!(ty(*underlying_type), "kotlin/Long");
        }
        other => panic!("{other:?}"),
    }

    // An inner class captures the outer type parameter.
    let iterator = s.class("kotlin/collections/AbstractList.IteratorImpl");
    let d = iterator.data();
    assert!(d.status.get().unwrap().has(sf::INNER));
    let outer = s.class("kotlin/collections/AbstractList");
    assert_eq!(&d.type_parameters[..], &outer.data().type_parameters[..]);

    let content = s.class("io/ktor/http/content/OutgoingContent");
    let inheritors: Vec<String> = content
        .data()
        .sealed_inheritors
        .get()
        .unwrap()
        .iter()
        .map(|c| c.as_string())
        .collect();
    assert!(
        inheritors.contains(&"io/ktor/http/content/OutgoingContent.NoContent".to_string()),
        "{inheritors:?}"
    );
    for i in content.data().sealed_inheritors.get().unwrap().iter() {
        assert!(s.providers().class_like(*i).is_some(), "{i:?}");
    }
    println!("{}", render::render_class(content));
    assert!(s.errors().is_empty(), "{:?}", s.errors());
}

#[test]
fn pure_java_classes_are_left_to_the_java_provider() {
    let Some(s) = session(&[stdlib()]) else {
        return;
    };
    if jdk_image().is_none() {
        eprintln!("skip: no JDK");
        return;
    }
    assert!(s
        .providers()
        .class_like(ClassId::from_string("java/util/ArrayList"))
        .is_none());
    assert!(s.providers().has_package(FqName::parse("java.util")));
}

#[test]
fn cached_lookups_are_fast() {
    let Some(s) = session(&[stdlib(), coroutines()]) else {
        return;
    };
    let ids: Vec<ClassId> = [
        "kotlin/collections/List",
        "kotlin/Unit",
        "kotlinx/coroutines/CoroutineScope",
        "kotlin/time/Duration",
    ]
    .iter()
    .map(|s| ClassId::from_string(s))
    .collect();
    let p = s.providers();
    for id in &ids {
        assert!(p.class_like(*id).is_some());
    }
    let n = 200_000;
    let start = std::time::Instant::now();
    for i in 0..n {
        std::hint::black_box(s.library.class_like(ids[i % ids.len()]));
    }
    let per = start.elapsed() / n as u32;
    eprintln!("cached class lookup: {per:?}");
    let mut out = Callables::new();
    let start = std::time::Instant::now();
    for _ in 0..n {
        out.clear();
        s.library.top_level_callables(
            FqName::parse("kotlin.collections"),
            Name::new("listOf"),
            &mut out,
        );
    }
    eprintln!("cached callable lookup: {:?}", start.elapsed() / n as u32);
    let _ = Projection::Star;
}
