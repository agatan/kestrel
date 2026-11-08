//! Synthetic self/mutual Java meta-annotations. No external jars or project sources.
use std::sync::Arc;

use ktrs_java::JavaSourceFile;
use ktrs_jvm::{Classpath, ClasspathOptions, RootCache};
use ktrs_resolve::java::enhancement::qualifiers::{AnnotationQualifierApplicabilityType as A, NullabilityQualifier};
use ktrs_resolve::java::enhancement::signature::class_default_qualifiers;
use ktrs_resolve::java::provider::{JavaSourceSymbolProvider, LibrarySession};
use ktrs_resolve::library::LibraryOptions;
use ktrs_resolve::java::session::{JavaLanguageSettings, JavaSession, LibraryJavaSession};
use ktrs_sema::name::ClassId;
use ktrs_sema::symbols::{ConstValue, SessionId};
use ktrs_sema::types::Projection;
use rayon::prelude::*;

const SOURCES: &[(&str, &str)] = &[
    ("test/Bound.java", "package test; public class Bound {}"),
    ("test/Generic.java", "package test; @Self(Generic.class) @Left(Generic.class) public class Generic<T extends Bound> {}"),
    (
        "javax/annotation/meta/TypeQualifierDefault.java",
        "package javax.annotation.meta; public @interface TypeQualifierDefault { java.lang.annotation.ElementType[] value(); }",
    ),
    (
        "javax/annotation/Nonnull.java",
        "package javax.annotation; public @interface Nonnull {}",
    ),
    (
        "test/Self.java",
        "package test; @Self(Generic.class) public @interface Self { Class<?> value(); }",
    ),
    (
        "test/Left.java",
        "package test; @Right(Generic.class) public @interface Left { Class<?> value(); }",
    ),
    (
        "test/Right.java",
        "package test; @Left(Generic.class) public @interface Right { Class<?> value(); }",
    ),
    (
        "test/Defaults.java",
        "package test; @Self(Generic.class) @Left(Generic.class) @javax.annotation.Nonnull @javax.annotation.meta.TypeQualifierDefault(java.lang.annotation.ElementType.PARAMETER) public @interface Defaults {}",
    ),
    (
        "test/Use.java",
        "package test; @Defaults public class Use {}",
    ),
];

#[test]
fn parallel_meta_annotation_headers() {
    // A bounded subprocess makes a deadlock fail the test instead of hanging the suite.
    const CHILD: &str = "KTRS_META_ANNOTATIONS_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "parallel_meta_annotation_headers", "--nocapture"])
            .env(CHILD, "1")
            .spawn()
            .unwrap();
        let start = std::time::Instant::now();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "meta-annotation child failed: {status}");
                return;
            }
            if start.elapsed() > std::time::Duration::from_secs(30) {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("parallel meta-annotation header completion deadlocked");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    // Fresh sessions make every round exercise cold, concurrently completed headers.
    for _ in 0..20 {
        let cp = Classpath::from_shared(Vec::new());
        let provider = Arc::new(JavaSourceSymbolProvider::new(
            SessionId(1),
            &cp,
            SOURCES
                .iter()
                .map(|(path, text)| JavaSourceFile {
                    path: (*path).into(),
                    text: Some((*text).into()),
                })
                .collect(),
            None,
        ));
        let session = Box::leak(Box::new(LibraryJavaSession::new(JavaLanguageSettings::default())));
        session.bind(vec![provider.clone()]);
        provider.facade.bind(session);
        check_headers(&pool, session);
        assert!(provider.facade.errors().is_empty(), "{:?}", provider.facade.errors());
    }

    // Exercise the binary finder/JVM provider using only these synthetic sources.
    let dir = std::env::temp_dir().join(format!("ktrs-meta-annotations-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).expect("remove synthetic Java fixture");
        }
    }
    let _cleanup = Cleanup(dir.clone());
    let mut javac = std::process::Command::new("javac");
    javac.arg("-d").arg(dir.join("classes"));
    for (path, text) in SOURCES {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        javac.arg(path);
    }
    assert!(javac
        .status()
        .expect("JDK javac is required for the binary Java regression")
        .success());
    let roots = RootCache::new(ClasspathOptions::default());
    let cp = Arc::new(roots.classpath([dir.join("classes")]));
    for _ in 0..20 {
        let lib = LibrarySession::new(
            cp.clone(),
            None,
            LibraryOptions::default(),
            JavaLanguageSettings::default(),
            Vec::new(),
        );
        check_headers(&pool, lib.session);
        assert!(lib.facade.errors().is_empty(), "{:?}", lib.facade.errors());
        assert!(lib.library.errors().is_empty(), "{:?}", lib.library.errors());
    }
}

fn check_headers(pool: &rayon::ThreadPool, session: &dyn JavaSession) {
    pool.install(|| {
        ["test/Self", "test/Left", "test/Right", "test/Defaults", "test/Use", "test/Generic"]
            .par_iter()
            .for_each(|id| {
                let sym = session.class_symbol(ClassId::from_string(id)).unwrap();
                assert!(sym.data().supertypes.get().is_some());
                if *id == "test/Use" {
                    let defaults = class_default_qualifiers(sym).expect("parameter defaults");
                    assert_eq!(
                        defaults.get(A::ValueParameter).unwrap().nullability_qualifier.qualifier,
                        NullabilityQualifier::NotNull
                    );
                    assert!(defaults.get(A::Field).is_none());
                }
            });
    });

    let annotations = session.class_annotations(ClassId::from_string("test/Self")).unwrap();
    let annotation = annotations
        .iter()
        .find(|a| a.class_id == ClassId::from_string("test/Self"))
        .unwrap();
    let ConstValue::Class(ty) = annotation.arguments[0].1 else {
        panic!("generic class literal")
    };
    let erased = ty.lower_bound_if_flexible().type_arguments()[0]
        .type_or_none()
        .expect("erased lower bound, not a star");
    assert_eq!(
        erased.lower_bound_if_flexible().class_id(),
        Some(ClassId::from_string("test/Bound"))
    );
    assert_eq!(ty.upper_bound_if_flexible().type_arguments(), &[Projection::Star]);
}
