//! Symbol providers (`FirSymbolProvider`): ClassId / top-level callable lookup.
//!
//! A session's lookup order mirrors FIR's `FirCompositeSymbolProvider` for a JVM module:
//! own sources, then dependency sessions' sources (other compilations of the build, in
//! classpath order), then binary libraries (classpath order, first wins), then built-ins.

use smallvec::SmallVec;

use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol};

pub type Callables = SmallVec<[CallableSymbol; 4]>;

pub trait SymbolProvider: Sync + Send {
    /// `getClassLikeSymbolByClassId`: classes, objects, interfaces, enums, annotation classes
    /// and type aliases.
    fn class_like(&self, id: ClassId) -> Option<ClassSymbol>;

    /// Declaration annotations only. Java providers must not enhance a class header here:
    /// enhancement itself resolves meta-annotations, including self-annotations.
    fn class_annotations(
        &self,
        id: ClassId,
    ) -> Option<&'static [ktrs_sema::symbols::AnnotationValue]> {
        self.class_like(id)
            .map(|c| c.data().annotations.get().map_or(&[][..], |a| &a[..]))
    }

    /// `getTopLevelCallableSymbolsTo`: top-level functions and properties named `name` in
    /// `package`, appended to `out`.
    fn top_level_callables(&self, package: FqName, name: Name, out: &mut Callables);

    /// `hasPackage` (used for qualifier resolution).
    fn has_package(&self, package: FqName) -> bool;

    /// For a package (internal form, `sun/awt/image`) that the classpath root `root` provides
    /// from a JDK image: the Java module owning it and whether that module exports the package
    /// to every module (`JavaModuleInfo.exports`). `None` for any other root.
    fn jdk_module_of_package(&self, _root: u32, _package: &str) -> Option<(String, bool)> {
        None
    }
}

/// `FirCompositeSymbolProvider`.
pub struct CompositeProvider<'a> {
    pub providers: Vec<&'a dyn SymbolProvider>,
}

impl SymbolProvider for CompositeProvider<'_> {
    fn class_annotations(
        &self,
        id: ClassId,
    ) -> Option<&'static [ktrs_sema::symbols::AnnotationValue]> {
        self.providers.iter().find_map(|p| p.class_annotations(id))
    }

    fn class_like(&self, id: ClassId) -> Option<ClassSymbol> {
        self.providers.iter().find_map(|p| p.class_like(id))
    }

    fn top_level_callables(&self, package: FqName, name: Name, out: &mut Callables) {
        for p in &self.providers {
            p.top_level_callables(package, name, out);
        }
    }

    fn has_package(&self, package: FqName) -> bool {
        self.providers.iter().any(|p| p.has_package(package))
    }

    fn jdk_module_of_package(&self, root: u32, package: &str) -> Option<(String, bool)> {
        self.providers.iter().find_map(|p| p.jdk_module_of_package(root, package))
    }
}

/// `FirCompositeSymbolProvider` owning its providers.
pub struct ChainProvider(pub Vec<std::sync::Arc<dyn SymbolProvider>>);

impl SymbolProvider for ChainProvider {
    fn class_annotations(&self, id: ClassId) -> Option<&'static [ktrs_sema::symbols::AnnotationValue]> {
        self.0.iter().find_map(|p| p.class_annotations(id))
    }

    fn class_like(&self, id: ClassId) -> Option<ClassSymbol> {
        self.0.iter().find_map(|p| p.class_like(id))
    }

    fn top_level_callables(&self, package: FqName, name: Name, out: &mut Callables) {
        for p in &self.0 {
            p.top_level_callables(package, name, out);
        }
    }

    fn has_package(&self, package: FqName) -> bool {
        self.0.iter().any(|p| p.has_package(package))
    }

    fn jdk_module_of_package(&self, root: u32, package: &str) -> Option<(String, bool)> {
        self.0.iter().find_map(|p| p.jdk_module_of_package(root, package))
    }
}
