//! Port of compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/java/deserialization/
//! OptionalAnnotationClassesProvider.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust.
//!
//! `@OptionalExpectation expect annotation class`es without an actual on the JVM (`kotlin.js.JsName`,
//! `kotlin.native.concurrent.ThreadLocal`, ...) have no class file: the `.kotlin_module` files of
//! the classpath carry their metadata (`Module.optional_annotation_class`), so that a use in
//! platform code resolves and is reported as OPTIONAL_DECLARATION_USAGE_IN_NON_COMMON_SOURCE.

use std::sync::{Arc, LazyLock, OnceLock};

use rustc_hash::{FxHashMap, FxHashSet};

use ktrs_jvm::metadata::module_mapping::ModuleMapping;
use ktrs_jvm::metadata::NameResolver;
use ktrs_jvm::RootKey;
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{ClassSymbol, Origin};

use super::annotations::BuiltinAnnotationDeserializer;
use super::cache::OnceMap;
use super::class::{deserialize_class, ClassSource, NestedLoader};
use super::consts::BuiltinConstDeserializer;
use super::context::{Context, DResult, Env, Names};
use super::types::FlexibleTypeFactory;
use super::{JvmLibraryProvider, LibraryError};
use crate::providers::{Callables, SymbolProvider};

/// The optional annotation classes of one `.kotlin_module`, deserialized once per process.
struct ModuleClasses {
    root: RootKey,
    module: &'static ModuleMapping,
    /// Class id -> index in `module.module.optional_annotation_class`.
    index: FxHashMap<ClassId, usize>,
    classes: OnceMap<ClassId, DResult<ClassSymbol>>,
}

static MODULE_CLASSES: LazyLock<OnceMap<usize, Result<ModuleClasses, LibraryError>>> = LazyLock::new(OnceMap::new);

impl ModuleClasses {
    fn read(root: RootKey, module: &'static ModuleMapping) -> Result<ModuleClasses, LibraryError> {
        let err = |e: &dyn std::fmt::Display| LibraryError { file: format!("root#{}!/META-INF/*.kotlin_module", root.0), message: format!("optional annotation class: {e}") };
        let mut index = FxHashMap::default();
        for (i, c) in module.module.optional_annotation_class.iter().enumerate() {
            let name = module.name_resolver.qualified_class_name(c.fq_name).map_err(|e| err(&e))?;
            let local = module.name_resolver.is_local_class_name(c.fq_name).map_err(|e| err(&e))?;
            index.insert(ClassId::from_string_with_local(&name, local), i);
        }
        Ok(ModuleClasses { root, module, index, classes: OnceMap::new() })
    }

    /// `extractClassMetadata` + `deserializeClassToSymbol`.
    fn class(&self, class_id: ClassId, parent: Option<&Context>) -> Option<&DResult<ClassSymbol>> {
        let index = *self.index.get(&class_id)?;
        Some(self.classes.get_or_init(&class_id, || {
            let names = Names::new(&self.module.name_resolver);
            let src = ClassSource {
                class_id,
                proto: &self.module.module.optional_annotation_class[index],
                names: &names,
                annotations: &BuiltinAnnotationDeserializer::OPTIONAL_ANNOTATION_CLASSES,
                consts: &BuiltinConstDeserializer,
                is_platform_const: false,
                flexible: FlexibleTypeFactory::Default,
                container: None,
                maybe_full_value_class: true,
            };
            deserialize_class(&Env { origin: Origin::Library { root: self.root.0 } }, &src, parent, self)
        }))
    }
}

impl NestedLoader for ModuleClasses {
    fn nested_class(&self, class_id: ClassId, parent: &Context) -> DResult<Option<ClassSymbol>> {
        match self.class(class_id, Some(parent)) {
            None => Ok(None),
            Some(r) => r.clone().map(Some),
        }
    }

    fn register_nested_type_alias(&self, _: ClassId, _: ClassSymbol) {}
}

/// `OptionalAnnotationClassesProvider` over the `.kotlin_module` files of a library provider's
/// classpath (`packagePartProvider.getAllOptionalAnnotationClasses()`); the first module that has
/// a class id wins.
pub struct OptionalAnnotationClassesProvider {
    library: Arc<JvmLibraryProvider>,
    modules: OnceLock<Vec<&'static ModuleClasses>>,
    packages: OnceLock<FxHashSet<FqName>>,
}

impl OptionalAnnotationClassesProvider {
    pub fn new(library: Arc<JvmLibraryProvider>) -> OptionalAnnotationClassesProvider {
        OptionalAnnotationClassesProvider { library, modules: OnceLock::new(), packages: OnceLock::new() }
    }

    fn modules(&self) -> &[&'static ModuleClasses] {
        self.modules.get_or_init(|| {
            let mut out = Vec::new();
            for (root, module) in self.library.modules() {
                if module.module.optional_annotation_class.is_empty() {
                    continue;
                }
                let key = *module as *const ModuleMapping as usize;
                match MODULE_CLASSES.get_or_init(&key, || ModuleClasses::read(*root, module)) {
                    Ok(m) => out.push(m),
                    Err(e) => self.library.report(e.clone()),
                }
            }
            out
        })
    }

    /// `optionalAnnotationClassesAndPackages.second`.
    fn packages(&self) -> &FxHashSet<FqName> {
        self.packages.get_or_init(|| self.modules().iter().flat_map(|m| m.index.keys().map(|id| id.package())).collect())
    }
}

impl SymbolProvider for OptionalAnnotationClassesProvider {
    fn class_like(&self, id: ClassId) -> Option<ClassSymbol> {
        for m in self.modules() {
            if let Some(r) = m.class(id, None) {
                return match r {
                    Ok(c) => Some(*c),
                    Err(e) => {
                        self.library.report(LibraryError { file: format!("root#{}!/META-INF/*.kotlin_module", m.root.0), message: format!("optional annotation class {id:?}: {}", e.0) });
                        None
                    }
                };
            }
        }
        None
    }

    fn top_level_callables(&self, _: FqName, _: Name, _: &mut Callables) {}

    fn has_package(&self, package: FqName) -> bool {
        self.packages().contains(&package)
    }
}
