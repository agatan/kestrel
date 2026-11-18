//! Port of compiler/fir/fir-deserialization/src/org/jetbrains/kotlin/fir/resolve/providers/impl/
//! firBuiltinSymbolProviders.kt (`AbstractFirBuiltinSymbolProvider`) and compiler/fir/fir-jvm/src/
//! org/jetbrains/kotlin/fir/java/deserialization/firBuiltinSymbolProviders.kt
//! (`FirJvmBuiltinsSymbolProvider`, `FirJvmClasspathBuiltinSymbolProvider`) from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust; the fallback built-ins (bundled with the compiler
//! upstream) are read from a caller-provided classpath (e.g. the kotlin-stdlib matching the
//! ported compiler).

use std::sync::{Arc, LazyLock, OnceLock};

use parking_lot::Mutex;
use rustc_hash::FxHashMap;

use ktrs_jvm::metadata::proto;
use ktrs_jvm::metadata::{BuiltInsPackageFragment, NameResolver, NameResolverImpl};
use ktrs_jvm::{Classpath, RootKey};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol, Origin};

use super::annotations::BuiltinAnnotationDeserializer;
use super::cache::OnceMap;
use super::class::{deserialize_class, ClassSource, NestedLoader};
use super::consts::BuiltinConstDeserializer;
use super::context::{Context, DResult, Env, Names};
use super::types::FlexibleTypeFactory;
use super::{LibraryError, LibraryOptions};
use crate::providers::{Callables, SymbolProvider};

/// `StandardClassIds.builtInsPackages`.
const BUILTINS_PACKAGES: [&str; 8] = [
    "kotlin",
    "kotlin.collections",
    "kotlin.ranges",
    "kotlin.annotation",
    "kotlin.reflect",
    "kotlin.internal",
    "kotlin.coroutines",
    "kotlin.concurrent.atomics",
];

/// `BuiltInsPackageFragmentWrapper`.
struct Fragment {
    package: FqName,
    file: String,
    name_resolver: NameResolverImpl,
    fragment: BuiltInsPackageFragment,
    package_proto: proto::Package,
    /// `classDataFinder`: class id -> index in `fragment.class`, with the deserialized symbol.
    classes: FxHashMap<ClassId, (usize, OnceLock<DResult<ClassSymbol>>)>,
    functions: FxHashMap<Name, (Vec<usize>, OnceLock<DResult<Box<[CallableSymbol]>>>)>,
}

static FRAGMENTS: LazyLock<
    OnceMap<(RootKey, FqName, LibraryOptions), Result<Fragment, LibraryError>>,
> = LazyLock::new(OnceMap::new);

impl Fragment {
    fn read(bytes: &[u8], package: FqName, file: String) -> Result<Fragment, LibraryError> {
        let err = |m: String| LibraryError {
            file: file.clone(),
            message: m,
        };
        let fragment = BuiltInsPackageFragment::parse(bytes).map_err(|e| err(e.to_string()))?;
        if !fragment
            .version
            .is_compatible_with_current_compiler_version()
        {
            return Err(err(format!(
                "Kotlin built-in definition format version is not supported: expected 1.0.7, actual {}. Please update Kotlin",
                fragment.version.0
            )));
        }
        let name_resolver = fragment.name_resolver();
        let mut classes = FxHashMap::default();
        for (i, c) in fragment.fragment.class.iter().enumerate() {
            let s = name_resolver
                .qualified_class_name(c.fq_name)
                .map_err(|e| err(e.to_string()))?;
            let local = name_resolver
                .is_local_class_name(c.fq_name)
                .map_err(|e| err(e.to_string()))?;
            classes.insert(
                ClassId::from_string_with_local(&s, local),
                (i, OnceLock::new()),
            );
        }
        let package_proto = fragment.fragment.package.clone().unwrap_or_default();
        let mut functions: FxHashMap<Name, (Vec<usize>, OnceLock<_>)> = FxHashMap::default();
        for (i, f) in package_proto.function.iter().enumerate() {
            let name = Name::new(
                &name_resolver
                    .string(f.name)
                    .map_err(|e| err(e.to_string()))?,
            );
            functions
                .entry(name)
                .or_insert_with(|| (Vec::new(), OnceLock::new()))
                .0
                .push(i);
        }
        Ok(Fragment {
            package,
            file,
            name_resolver,
            fragment,
            package_proto,
            classes,
            functions,
        })
    }

    fn env(&self) -> Env {
        Env {
            origin: Origin::BuiltIns,
        }
    }

    /// `findAndDeserializeClass(classId, parentContext)`.
    fn class(&self, class_id: ClassId, parent: Option<&Context>) -> Option<&DResult<ClassSymbol>> {
        let (index, slot) = self.classes.get(&class_id)?;
        Some(slot.get_or_init(|| {
            let class_proto = &self.fragment.fragment.class[*index];
            let names = Names::new(&self.name_resolver);
            let src = ClassSource {
                class_id,
                proto: class_proto,
                names: &names,
                annotations: &BuiltinAnnotationDeserializer::BUILTINS,
                consts: &BuiltinConstDeserializer,
                is_platform_const: false,
                flexible: FlexibleTypeFactory::Default,
                container: None,
                maybe_full_value_class: true,
            };
            deserialize_class(&self.env(), &src, parent, self)
        }))
    }

    fn functions(&self, name: Name) -> Option<&DResult<Box<[CallableSymbol]>>> {
        let (indices, slot) = self.functions.get(&name)?;
        Some(slot.get_or_init(|| {
            let env = self.env();
            let names = Names::new(&self.name_resolver);
            let table = ktrs_jvm::metadata::TypeTable::new(self.package_proto.type_table.as_ref());
            let ctx = Context::root(
                &env,
                &names,
                &table,
                &BuiltinAnnotationDeserializer::BUILTINS,
                FlexibleTypeFactory::Default,
                &BuiltinConstDeserializer,
                self.package,
                None,
                &[],
            )?;
            indices
                .iter()
                .map(|&i| ctx.load_function(&self.package_proto.function[i], None, None))
                .collect()
        }))
    }
}

impl NestedLoader for Fragment {
    fn nested_class(&self, class_id: ClassId, parent: &Context) -> DResult<Option<ClassSymbol>> {
        match self.class(class_id, Some(parent)) {
            None => Ok(None),
            Some(r) => r.clone().map(Some),
        }
    }

    /// Nested type aliases of built-ins are not exposed by the provider upstream either.
    fn register_nested_type_alias(&self, _: ClassId, _: ClassSymbol) {}
}

/// One `AbstractFirBuiltinSymbolProvider`: the `.kotlin_builtins` fragments of a classpath.
struct BuiltinFragments {
    classpath: Arc<Classpath>,
    options: LibraryOptions,
    fragments: OnceLock<FxHashMap<FqName, &'static Fragment>>,
}

impl BuiltinFragments {
    fn fragments(
        &self,
        errors: &Mutex<Vec<LibraryError>>,
    ) -> &FxHashMap<FqName, &'static Fragment> {
        self.fragments.get_or_init(|| {
            let mut out = FxHashMap::default();
            for package in BUILTINS_PACKAGES {
                let internal = package.replace('.', "/");
                let resource = match self.classpath.find_kotlin_builtins(&internal) {
                    Ok(Some(r)) => r,
                    Ok(None) => continue,
                    Err(e) => {
                        errors.lock().push(LibraryError {
                            file: format!("<classpath>/{internal}"),
                            message: e.to_string(),
                        });
                        continue;
                    }
                };
                let fq = FqName::parse(package);
                let file = format!("root#{}!/{}", resource.root_key.0, resource.path);
                match FRAGMENTS.get_or_init(&(resource.root_key, fq, self.options), || {
                    Fragment::read(&resource.bytes, fq, file)
                }) {
                    Ok(f) => {
                        out.insert(fq, f);
                    }
                    Err(e) => errors.lock().push(e.clone()),
                }
            }
            out
        })
    }
}

/// `FirJvmBuiltinsSymbolProvider`: built-ins from the `.kotlin_builtins` files of the classpath
/// (`FirJvmClasspathBuiltinSymbolProvider`), then from the fallback built-ins
/// (`FirFallbackBuiltinSymbolProvider`).
pub struct BuiltinsProvider {
    classpath: BuiltinFragments,
    fallback: Option<BuiltinFragments>,
    errors: Mutex<Vec<LibraryError>>,
}

impl BuiltinsProvider {
    pub fn new(
        classpath: Arc<Classpath>,
        fallback: Option<Arc<Classpath>>,
        options: LibraryOptions,
    ) -> BuiltinsProvider {
        BuiltinsProvider {
            classpath: BuiltinFragments {
                classpath,
                options,
                fragments: OnceLock::new(),
            },
            fallback: fallback.map(|classpath| BuiltinFragments {
                classpath,
                options,
                fragments: OnceLock::new(),
            }),
            errors: Mutex::new(Vec::new()),
        }
    }

    pub fn errors(&self) -> Vec<LibraryError> {
        self.errors.lock().clone()
    }

    fn providers(&self) -> impl Iterator<Item = &FxHashMap<FqName, &'static Fragment>> {
        std::iter::once(&self.classpath)
            .chain(self.fallback.as_ref())
            .map(|p| p.fragments(&self.errors))
    }

    fn report<T: Clone>(&self, r: &DResult<T>, file: &str) -> Option<T> {
        match r {
            Ok(v) => Some(v.clone()),
            Err(e) => {
                self.errors.lock().push(LibraryError {
                    file: file.to_string(),
                    message: e.0.clone(),
                });
                None
            }
        }
    }
}

impl SymbolProvider for BuiltinsProvider {
    fn class_like(&self, id: ClassId) -> Option<ClassSymbol> {
        for fragments in self.providers() {
            if let Some(f) = fragments.get(&id.package()) {
                if let Some(r) = f.class(id, None) {
                    return self.report(r, &f.file);
                }
            }
        }
        None
    }

    fn top_level_callables(&self, package: FqName, name: Name, out: &mut Callables) {
        // The fallback is only consulted when the classpath built-ins have nothing.
        for fragments in self.providers() {
            if let Some(f) = fragments.get(&package) {
                if let Some(r) = f.functions(name) {
                    if let Some(found) = self.report(r, &f.file) {
                        if !found.is_empty() {
                            out.extend(found.iter().copied());
                            return;
                        }
                    }
                }
            }
        }
    }

    fn has_package(&self, package: FqName) -> bool {
        self.providers().any(|f| f.contains_key(&package))
    }
}
