//! Port of compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/java/JavaSymbolProvider.kt and of the
//! Java parts of `FirJvmSessionFactory` (wiring of the binary Java facade into
//! `JvmClassFileBasedSymbolProvider`) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.

use std::sync::Arc;

use ktrs_java::{ExternalClassProvider, JavaModelSession, JavaSourceFile};
use ktrs_jvm::Classpath;
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{ClassSymbol, SessionId, Status};
use ktrs_sema::types::TypeId;

use super::external::{KotlinClassSource, KotlinClassesForJava};
use super::facade::{FacadeKind, JavaFacade};
use super::session::{JavaLanguageSettings, LibraryJavaSession};
use crate::library::{BuiltinsProvider, JavaClassFinder, JvmLibraryProvider, LibraryOptions, OptionalAnnotationClassesProvider};
use crate::providers::{Callables, SymbolProvider};

/// A copy of a classpath over the same (shared) roots.
fn same_roots(classpath: &Classpath) -> Classpath {
    Classpath::from_shared((0..classpath.len() as u32).map(|i| classpath.root_handle(i).clone()).collect())
}

/// The binary Java half of `JvmClassFileBasedSymbolProvider` (`FirJavaFacade` over class files).
pub struct BinaryJavaClassFinder {
    pub facade: &'static JavaFacade,
}

impl JavaClassFinder for BinaryJavaClassFinder {
    fn find_java_class_annotations(
        &self,
        _classpath: &Classpath,
        class_id: ClassId,
    ) -> Option<&'static [ktrs_sema::symbols::AnnotationValue]> {
        self.facade.class_annotations(class_id)
    }

    fn find_java_class(&self, _classpath: &Classpath, class_id: ClassId) -> Option<ClassSymbol> {
        self.facade.class_symbol(class_id)
    }
}

/// The library session of a classpath with Java support: the class file provider (Kotlin and
/// Java classes), the built-ins, and the Java facade bound to them.
pub struct LibrarySession {
    pub library: Arc<JvmLibraryProvider>,
    pub builtins: Arc<BuiltinsProvider>,
    /// `OptionalAnnotationClassesProvider` (shared library session: after every other provider).
    pub optional_annotations: Arc<OptionalAnnotationClassesProvider>,
    pub facade: &'static JavaFacade,
    pub session: &'static LibraryJavaSession,
}

impl LibrarySession {
    /// `FirJvmSessionFactory.createLibrarySession` for one classpath. `extra` providers (e.g. the
    /// synthetic function interfaces) come last in the lookup order.
    pub fn new(
        classpath: Arc<Classpath>,
        builtins_fallback: Option<Arc<Classpath>>,
        options: LibraryOptions,
        settings: JavaLanguageSettings,
        extra: Vec<Arc<dyn SymbolProvider>>,
    ) -> LibrarySession {
        let model = JavaModelSession::new(same_roots(&classpath), Vec::new(), None);
        let facade = JavaFacade::new(model, FacadeKind::Library);
        let library = Arc::new(JvmLibraryProvider::new(
            classpath.clone(),
            options,
            Some(Arc::new(BinaryJavaClassFinder { facade })),
        ));
        let builtins = Arc::new(BuiltinsProvider::new(classpath, builtins_fallback, options));
        let session: &'static LibraryJavaSession = Box::leak(Box::new(LibraryJavaSession::new(settings)));
        let mut providers: Vec<Arc<dyn SymbolProvider>> = vec![library.clone(), builtins.clone()];
        providers.extend(extra);
        let optional_annotations = Arc::new(OptionalAnnotationClassesProvider::new(library.clone()));
        providers.push(optional_annotations.clone());
        session.bind(providers);
        facade.bind(session);
        LibrarySession {
            library,
            builtins,
            optional_annotations,
            facade,
            session,
        }
    }
}

/// `JavaSymbolProvider` over the Java sources of a source session. The facade's model also sees
/// the classpath (for resolving names in Java sources); only source classes are provided.
pub struct JavaSourceSymbolProvider {
    pub facade: &'static JavaFacade,
}

impl JavaSourceSymbolProvider {
    /// Creates the provider; bind the facade to the source session (`facade.bind`) before use.
    pub fn new(
        session: SessionId,
        classpath: &Classpath,
        sources: Vec<JavaSourceFile>,
        external: Option<Box<dyn ExternalClassProvider>>,
    ) -> JavaSourceSymbolProvider {
        let model = JavaModelSession::new(same_roots(classpath), sources, external).finding_source_classes_by_file_name();
        JavaSourceSymbolProvider {
            facade: JavaFacade::new(model, FacadeKind::Source(session)),
        }
    }

    /// `hasTopLevelClassOf`.
    fn has_top_level_class_of(&self, id: ClassId) -> bool {
        let top = id.relative().segments()[0];
        match self.facade.model().source_class_names_in_package(id.package()) {
            Ok(names) => names.contains(&top),
            Err(e) => {
                self.facade.report(format!("Java source index: {e}"));
                false
            }
        }
    }
}

impl SymbolProvider for JavaSourceSymbolProvider {
    fn class_annotations(
        &self,
        id: ClassId,
    ) -> Option<&'static [ktrs_sema::symbols::AnnotationValue]> {
        if !self.has_top_level_class_of(id) {
            return None;
        }
        self.facade.class_annotations(id)
    }

    fn class_like(&self, id: ClassId) -> Option<ClassSymbol> {
        if !self.has_top_level_class_of(id) {
            return None;
        }
        self.facade.class_symbol(id)
    }

    fn top_level_callables(&self, _package: FqName, _name: Name, _out: &mut Callables) {}

    fn has_package(&self, package: FqName) -> bool {
        self.facade.has_package(package)
    }
}

/// The Kotlin classes Java sources of a module see: its Kotlin sources and those of the modules
/// it depends on, through their providers (statuses and supertypes as far as computed).
struct ProviderKotlinClasses {
    providers: Vec<Arc<dyn SymbolProvider>>,
}

impl KotlinClassSource for ProviderKotlinClasses {
    fn kotlin_class(&self, id: ClassId) -> Option<ClassSymbol> {
        self.providers.iter().find_map(|p| p.class_like(id))
    }
    fn status(&self, class: ClassSymbol) -> Status {
        match class.data().status.get() {
            Some(s) => *s,
            // Before STATUS: public final (the declared modifiers are not known here).
            None => Status {
                visibility: ktrs_sema::hir::Visibility::Public,
                modality: ktrs_sema::hir::Modality::Final,
                flags: 0,
            },
        }
    }
    fn supertypes(&self, class: ClassSymbol) -> Option<&'static [TypeId]> {
        class.data().supertypes.get().map(|s| &s[..])
    }
}

/// `JavaSymbolProvider` over the Java sources of a JVM source session
/// (`FirJvmSessionFactory.createSourceSession`): the Java facade resolves names in the session's
/// Kotlin sources (`kotlin`, own then dependencies'), the Java sources and the library providers.
pub fn java_source_provider(
    session: SessionId,
    classpath: &Classpath,
    files: Vec<JavaSourceFile>,
    kotlin: Vec<Arc<dyn SymbolProvider>>,
    library: Vec<Arc<dyn SymbolProvider>>,
    settings: JavaLanguageSettings,
) -> Arc<JavaSourceSymbolProvider> {
    let external: Box<dyn ExternalClassProvider> = Box::new(KotlinClassesForJava {
        source: ProviderKotlinClasses { providers: kotlin.clone() },
    });
    let provider = Arc::new(JavaSourceSymbolProvider::new(session, classpath, files, Some(external)));
    let java_session: &'static LibraryJavaSession = Box::leak(Box::new(LibraryJavaSession::new(settings)));
    let mut providers: Vec<Arc<dyn SymbolProvider>> = kotlin;
    providers.insert(1.min(providers.len()), provider.clone());
    providers.extend(library);
    java_session.bind(providers);
    provider.facade.bind(java_session);
    provider
}
