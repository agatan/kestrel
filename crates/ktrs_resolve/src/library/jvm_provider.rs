//! Port of compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/java/deserialization/
//! JvmClassFileBasedSymbolProvider.kt, compiler/fir/fir-deserialization/src/org/jetbrains/kotlin/
//! fir/deserialization/AbstractFirDeserializedSymbolProvider.kt and the package part lookup of
//! compiler/frontend.common.jvm/src/org/jetbrains/kotlin/load/kotlin/JvmPackagePartProviderBase.kt
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; caches are process-wide per
//! classpath root (see the module docs).

use std::sync::{Arc, LazyLock, OnceLock};

use parking_lot::Mutex;
use rustc_hash::{FxHashMap, FxHashSet};

use ktrs_jvm::classfile::ClassFile;
use ktrs_jvm::metadata::flags::ClassFlags;
use ktrs_jvm::metadata::proto::{self, ClassKind as ProtoClassKind};
use ktrs_jvm::metadata::{
    JvmNameResolver, KotlinClassHeader, KotlinClassKind, KotlinMetadata, ModuleMapping, TypeTable,
};
use ktrs_jvm::{Classpath, Root, RootId, RootKey};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol, Origin};

use super::cache::{MemoMap, OnceMap};
use super::class::{deserialize_class, ClassSource, NestedLoader, NestedRegistry};
use super::consts::{FieldConstant, JvmConstDeserializer};
use super::context::{fail, Context, DResult, Env, Names};
use super::extras::ContainerSource;
use super::jvm_annotations::{BinaryClassAnnotations, JvmBinaryAnnotationDeserializer};
use super::jvm_names::{
    InnerClassesInfo, DEFAULT_IMPLS_CLASS_NAME, REPEATABLE_CONTAINER_META_ANNOTATION_DESC,
};
use super::types::FlexibleTypeFactory;
use super::{LibraryError, LibraryOptions};
use crate::providers::{Callables, SymbolProvider};

/// The binary Java half of `JvmClassFileBasedSymbolProvider` (`FirJavaFacade.findClass` +
/// `convertJavaClassToFir`): called for class files without Kotlin metadata, in the same
/// classpath position as Kotlin classes. Nested classes are only asked for when their outermost
/// class is a Java class.
pub trait JavaClassFinder: Send + Sync {
    fn find_java_class_annotations(
        &self,
        classpath: &Classpath,
        class_id: ClassId,
    ) -> Option<&'static [ktrs_sema::symbols::AnnotationValue]>;

    fn find_java_class(&self, classpath: &Classpath, class_id: ClassId) -> Option<ClassSymbol>;
}

/// JVM internal name of a class id: `a/b/Outer$Inner`.
pub(crate) fn internal_name(class_id: ClassId) -> String {
    let package = class_id.package().as_string().replace('.', "/");
    let relative = class_id.relative().as_string().replace('.', "$");
    if package.is_empty() {
        relative
    } else {
        format!("{package}/{relative}")
    }
}

fn root_file(root: RootKey, path: &str) -> String {
    format!("root#{}!/{path}", root.0)
}

/// A top-level (or standalone-loaded nested) Kotlin class with the nested classifiers that were
/// deserialized with it.
pub(crate) struct LoadedClass {
    pub(crate) symbol: ClassSymbol,
    pub(crate) nested: FxHashMap<ClassId, ClassSymbol>,
}

enum ClassFileLoad {
    Kotlin(LoadedClass),
    /// No usable Kotlin header: a Java class.
    Java,
    /// A Kotlin class file that is not a class (facade, synthetic class, ...) or whose metadata
    /// names another class id.
    NotAClass,
}

type GlobalResult<T> = Result<T, Arc<LibraryError>>;

static CLASS_FILES: LazyLock<
    OnceMap<(RootKey, Box<str>, LibraryOptions), GlobalResult<ClassFileLoad>>,
> = LazyLock::new(OnceMap::new);
static PACKAGE_PARTS: LazyLock<
    OnceMap<(RootKey, Box<str>, FqName, LibraryOptions), GlobalResult<Option<PackagePart>>>,
> = LazyLock::new(OnceMap::new);
static MODULES: LazyLock<
    OnceMap<(RootKey, Box<str>, LibraryOptions), GlobalResult<ModuleMapping>>,
> = LazyLock::new(OnceMap::new);

fn read_file<'r>(root: &'r Root, path: &str) -> DResult<Option<std::borrow::Cow<'r, [u8]>>> {
    Ok(root.read(path)?)
}

/// `SpecialJvmAnnotations.isAnnotatedWithContainerMetaAnnotation` for a class in `root`.
fn is_annotated_with_container_meta(root: &Root, class_id: ClassId) -> DResult<bool> {
    let Some(bytes) = read_file(root, &format!("{}.class", internal_name(class_id)))? else {
        return Ok(false);
    };
    let class = ClassFile::parse(&bytes)?;
    if KotlinClassHeader::read(&class).is_none() {
        return Ok(false);
    }
    let annotated = class
        .annotations
        .all()
        .any(|a| a.type_descriptor == REPEATABLE_CONTAINER_META_ANNOTATION_DESC);
    Ok(annotated)
}

fn binary_annotations(root: &Root, class: &ClassFile<'_>) -> DResult<BinaryClassAnnotations> {
    BinaryClassAnnotations::read(class, &|c| is_annotated_with_container_meta(root, c))
}

fn container_source(
    root: RootKey,
    internal: &str,
    facade: Option<&str>,
    header: &KotlinClassHeader,
    options: LibraryOptions,
) -> ContainerSource {
    ContainerSource {
        root,
        internal_name: internal.into(),
        facade_internal_name: facade.map(Into::into),
        metadata_version: header.metadata_version.clone(),
        is_incompatible: !header
            .metadata_version
            .is_compatible(&options.metadata_version()),
        is_pre_release: header.is_pre_release(),
        is_unstable_jvm_ir_binary: header.is_unstable_jvm_ir_binary(),
    }
}

/// A parsed Kotlin class (`KotlinClassFinder.findKotlinClassOrContent` + `readClassDataFrom`).
struct KotlinClassData {
    header: KotlinClassHeader,
    name_resolver: JvmNameResolver,
    class: Box<proto::Class>,
    annotations: BinaryClassAnnotations,
}

enum Parsed {
    Kotlin(Box<KotlinClassData>),
    Java,
    NotAClass,
}

/// Reads a class file that must be a Kotlin `CLASS` with id `class_id`
/// (`extractClassMetadata`).
fn parse_class_file(
    root: &Root,
    bytes: &[u8],
    class_id: ClassId,
    options: LibraryOptions,
) -> DResult<Parsed> {
    let class = ClassFile::parse(bytes)?;
    let Some(header) = KotlinClassHeader::read_with(&class, &options.metadata_version()) else {
        return Ok(Parsed::Java);
    };
    if header.kind != KotlinClassKind::Class {
        return Ok(Parsed::NotAClass);
    }
    let own_id = InnerClassesInfo::new(&class.inner_classes)
        .resolve_name_by_internal_name(&class.this_class);
    if own_id != class_id {
        return Ok(Parsed::NotAClass);
    }
    if header.strings.is_none() {
        return Ok(Parsed::NotAClass);
    }
    let KotlinMetadata::Class {
        name_resolver,
        class: proto,
    } = header.decode()?
    else {
        return fail("CLASS header decoded to another kind");
    };
    let annotations = binary_annotations(root, &class)?;
    Ok(Parsed::Kotlin(Box::new(KotlinClassData {
        header,
        name_resolver,
        class: proto,
        annotations,
    })))
}

/// Deserializes Kotlin classes of one root, nested classes included.
struct RootClassLoader<'r> {
    root: &'r Root,
    root_key: RootKey,
    options: LibraryOptions,
    env: Env,
    registry: NestedRegistry,
}

impl RootClassLoader<'_> {
    fn deserialize(
        &self,
        internal: &str,
        class_id: ClassId,
        data: &KotlinClassData,
        parent: Option<&Context>,
    ) -> DResult<ClassSymbol> {
        let is_interface = ClassFlags(data.class.flags()).kind() == Some(ProtoClassKind::Interface);
        let default_impls = if is_interface {
            let path = format!("{internal}${DEFAULT_IMPLS_CLASS_NAME}.class");
            match read_file(self.root, &path)? {
                Some(bytes) => {
                    let class = ClassFile::parse(&bytes)?;
                    match KotlinClassHeader::read_with(&class, &self.options.metadata_version()) {
                        Some(_) => Some(Arc::new(binary_annotations(self.root, &class)?)),
                        None => None,
                    }
                }
                None => None,
            }
        } else {
            None
        };
        let is_companion =
            ClassFlags(data.class.flags()).kind() == Some(ProtoClassKind::CompanionObject);
        let inherited = if is_companion {
            parent.and_then(|p| p.annotations.inheritable_member_annotations())
        } else {
            None
        };
        let field_constants = data.annotations.field_constants.clone();
        let annotations = JvmBinaryAnnotationDeserializer {
            info: Arc::new(BinaryClassAnnotations {
                class_annotations: data.annotations.class_annotations.clone(),
                member: data.annotations.member.clone(),
                annotation_defaults: data.annotations.annotation_defaults.clone(),
                throws: data.annotations.throws.clone(),
                field_constants: field_constants.clone(),
            }),
            inherited,
            default_impls,
            annotations_in_metadata: self.options.annotations_in_metadata(),
        };
        let consts = JvmConstDeserializer {
            fields: field_constants,
        };
        let names = Names::new(&data.name_resolver);
        let src = ClassSource {
            class_id,
            proto: &data.class,
            names: &names,
            annotations: &annotations,
            consts: &consts,
            is_platform_const: true,
            flexible: FlexibleTypeFactory::JavaAware,
            container: Some(Arc::new(container_source(
                self.root_key,
                internal,
                None,
                &data.header,
                self.options,
            ))),
            // `FirJvmDeserializationExtension.isMaybeFullValueClass`: metadata >= 2.4.0.
            maybe_full_value_class: data.header.metadata_version.version.is_at_least(2, 4, 0),
        };
        deserialize_class(&self.env, &src, parent, self)
    }
}

impl NestedLoader for RootClassLoader<'_> {
    fn nested_class(&self, class_id: ClassId, parent: &Context) -> DResult<Option<ClassSymbol>> {
        let internal = internal_name(class_id);
        let Some(bytes) = read_file(self.root, &format!("{internal}.class"))? else {
            return Ok(None);
        };
        // A nested class of a Kotlin class must be a Kotlin class (`parentContext != null`).
        let Parsed::Kotlin(data) = parse_class_file(self.root, &bytes, class_id, self.options)?
        else {
            return Ok(None);
        };
        let symbol = self.deserialize(&internal, class_id, &data, Some(parent))?;
        self.registry.insert(class_id, symbol);
        Ok(Some(symbol))
    }

    fn register_nested_type_alias(&self, class_id: ClassId, symbol: ClassSymbol) {
        self.registry.insert(class_id, symbol);
    }
}

fn load_class_file(
    root: &Root,
    root_key: RootKey,
    internal: &str,
    class_id: ClassId,
    options: LibraryOptions,
) -> DResult<ClassFileLoad> {
    let Some(bytes) = read_file(root, &format!("{internal}.class"))? else {
        return Ok(ClassFileLoad::NotAClass);
    };
    let data = match parse_class_file(root, &bytes, class_id, options)? {
        Parsed::Kotlin(d) => d,
        Parsed::Java => return Ok(ClassFileLoad::Java),
        Parsed::NotAClass => return Ok(ClassFileLoad::NotAClass),
    };
    let loader = RootClassLoader {
        root,
        root_key,
        options,
        env: Env {
            origin: Origin::Library { root: root_key.0 },
        },
        registry: NestedRegistry::default(),
    };
    let symbol = loader.deserialize(internal, class_id, &data, None)?;
    Ok(ClassFileLoad::Kotlin(LoadedClass {
        symbol,
        nested: loader.registry.map.into_inner(),
    }))
}

/// A decoded file facade or multifile class part (`PackagePartsCacheData`), whose callables and
/// type aliases are deserialized per name on first request.
pub(crate) struct PackagePart {
    root_key: RootKey,
    package: FqName,
    name_resolver: JvmNameResolver,
    proto: proto::Package,
    table: TypeTable,
    annotations: JvmBinaryAnnotationDeserializer,
    consts: JvmConstDeserializer,
    container: Arc<ContainerSource>,
    functions: FxHashMap<Name, (Vec<usize>, OnceLock<DResult<Box<[CallableSymbol]>>>)>,
    properties: FxHashMap<Name, (Vec<usize>, OnceLock<DResult<Box<[CallableSymbol]>>>)>,
    type_aliases: FxHashMap<Name, (Vec<usize>, OnceLock<DResult<ClassSymbol>>)>,
}

impl PackagePart {
    fn read(
        root: &Root,
        root_key: RootKey,
        internal: &str,
        package: FqName,
        options: LibraryOptions,
    ) -> DResult<Option<PackagePart>> {
        let Some(bytes) = read_file(root, &format!("{internal}.class"))? else {
            return Ok(None);
        };
        let class = ClassFile::parse(&bytes)?;
        let Some(header) = KotlinClassHeader::read_with(&class, &options.metadata_version()) else {
            return Ok(None);
        };
        // Only file facades and multifile class parts carry package metadata.
        if !matches!(
            header.kind,
            KotlinClassKind::FileFacade | KotlinClassKind::MultifileClassPart
        ) || header.strings.is_none()
        {
            return Ok(None);
        }
        let (name_resolver, proto) = match header.decode()? {
            KotlinMetadata::FileFacade {
                name_resolver,
                package,
            }
            | KotlinMetadata::MultifileClassPart {
                name_resolver,
                package,
                ..
            } => (name_resolver, *package),
            _ => return fail("package part header decoded to another kind"),
        };
        let facade = header
            .multifile_class_name()
            .filter(|f| !f.is_empty())
            .map(str::to_owned);
        let annotations = binary_annotations(root, &class)?;
        // `FirJvmConstDeserializer(facadeBinaryClass ?: kotlinClass)`.
        let field_constants: Arc<FxHashMap<Name, (Box<str>, FieldConstant)>> = match &facade {
            Some(f) => match read_file(root, &format!("{f}.class"))? {
                Some(facade_bytes) => {
                    let facade_class = ClassFile::parse(&facade_bytes)?;
                    if KotlinClassHeader::read_with(&facade_class, &options.metadata_version())
                        .is_some()
                    {
                        binary_annotations(root, &facade_class)?.field_constants
                    } else {
                        annotations.field_constants.clone()
                    }
                }
                None => annotations.field_constants.clone(),
            },
            None => annotations.field_constants.clone(),
        };
        let index = |items: &mut dyn Iterator<Item = i32>| -> DResult<FxHashMap<Name, Vec<usize>>> {
            let mut map: FxHashMap<Name, Vec<usize>> = FxHashMap::default();
            for (i, n) in items.enumerate() {
                map.entry(Name::new(&ktrs_jvm::metadata::NameResolver::string(
                    &name_resolver,
                    n,
                )?))
                .or_default()
                .push(i);
            }
            Ok(map)
        };
        let functions = index(&mut proto.function.iter().map(|f| f.name))?;
        let properties = index(&mut proto.property.iter().map(|p| p.name))?;
        let type_aliases = index(&mut proto.type_alias.iter().map(|a| a.name))?;
        let container = Arc::new(container_source(
            root_key,
            internal,
            facade.as_deref(),
            &header,
            options,
        ));
        Ok(Some(PackagePart {
            root_key,
            package,
            table: TypeTable::new(proto.type_table.as_ref()),
            proto,
            name_resolver,
            consts: JvmConstDeserializer {
                fields: field_constants,
            },
            annotations: JvmBinaryAnnotationDeserializer {
                info: Arc::new(annotations),
                inherited: None,
                default_impls: None,
                annotations_in_metadata: options.annotations_in_metadata(),
            },
            container,
            functions: functions
                .into_iter()
                .map(|(k, v)| (k, (v, OnceLock::new())))
                .collect(),
            properties: properties
                .into_iter()
                .map(|(k, v)| (k, (v, OnceLock::new())))
                .collect(),
            type_aliases: type_aliases
                .into_iter()
                .map(|(k, v)| (k, (v, OnceLock::new())))
                .collect(),
        }))
    }

    fn with_context<T>(&self, f: impl FnOnce(&Context) -> DResult<T>) -> DResult<T> {
        let env = Env {
            origin: Origin::Library {
                root: self.root_key.0,
            },
        };
        let names = Names::new(&self.name_resolver);
        let ctx = Context::root(
            &env,
            &names,
            &self.table,
            &self.annotations,
            FlexibleTypeFactory::JavaAware,
            &self.consts,
            self.package,
            None,
            &[],
        )?;
        f(&ctx)
    }

    fn file(&self) -> String {
        root_file(
            self.root_key,
            &format!("{}.class", self.container.internal_name),
        )
    }

    fn functions(&self, name: Name) -> Result<&[CallableSymbol], LibraryError> {
        let Some((indices, slot)) = self.functions.get(&name) else {
            return Ok(&[]);
        };
        let r = slot.get_or_init(|| {
            self.with_context(|ctx| {
                indices
                    .iter()
                    .map(|&i| {
                        ctx.load_function(&self.proto.function[i], None, Some(&self.container))
                    })
                    .collect()
            })
        });
        r.as_deref().map_err(|e| LibraryError {
            file: self.file(),
            message: e.0.clone(),
        })
    }

    fn properties(&self, name: Name) -> Result<&[CallableSymbol], LibraryError> {
        let Some((indices, slot)) = self.properties.get(&name) else {
            return Ok(&[]);
        };
        let r = slot.get_or_init(|| {
            self.with_context(|ctx| {
                indices
                    .iter()
                    .map(|&i| {
                        ctx.load_property(&self.proto.property[i], None, Some(&self.container))
                            .map(|(s, _)| s)
                    })
                    .collect()
            })
        });
        r.as_deref().map_err(|e| LibraryError {
            file: self.file(),
            message: e.0.clone(),
        })
    }

    /// `findAndDeserializeTypeAlias` for this part (`ids.single()`).
    fn type_alias(&self, class_id: ClassId) -> Option<Result<ClassSymbol, LibraryError>> {
        let (indices, slot) = self.type_aliases.get(&class_id.short_name())?;
        let r = slot.get_or_init(|| {
            if indices.len() != 1 {
                return fail(format!(
                    "{} type aliases named {}",
                    indices.len(),
                    class_id.short_name()
                ));
            }
            self.with_context(|ctx| {
                ctx.load_type_alias(&self.proto.type_alias[indices[0]], class_id)
            })
        });
        Some(r.clone().map_err(|e| LibraryError {
            file: self.file(),
            message: e.0,
        }))
    }

    pub(crate) fn callable_names(&self) -> impl Iterator<Item = Name> + '_ {
        self.functions.keys().chain(self.properties.keys()).copied()
    }
}

/// `JvmClassFileBasedSymbolProvider` for one classpath.
pub struct JvmLibraryProvider {
    classpath: Arc<Classpath>,
    options: LibraryOptions,
    java: Option<Arc<dyn JavaClassFinder>>,
    /// Every `.kotlin_module` of the classpath, in classpath order (`loadedModules`).
    modules: OnceLock<Vec<(RootKey, &'static ModuleMapping)>>,
    /// `computePackageSetWithNonClassDeclarations`.
    module_packages: OnceLock<FxHashSet<FqName>>,
    classes: MemoMap<ClassId, Option<ClassSymbol>>,
    package_parts: MemoMap<FqName, Arc<[&'static PackagePart]>>,
    callables: MemoMap<(FqName, Name), Arc<[CallableSymbol]>>,
    errors: Mutex<Vec<LibraryError>>,
}

impl JvmLibraryProvider {
    pub fn new(
        classpath: Arc<Classpath>,
        options: LibraryOptions,
        java: Option<Arc<dyn JavaClassFinder>>,
    ) -> JvmLibraryProvider {
        JvmLibraryProvider {
            classpath,
            options,
            java,
            modules: OnceLock::new(),
            module_packages: OnceLock::new(),
            classes: MemoMap::new(),
            package_parts: MemoMap::new(),
            callables: MemoMap::new(),
            errors: Mutex::new(Vec::new()),
        }
    }

    pub fn classpath(&self) -> &Arc<Classpath> {
        &self.classpath
    }

    /// Every error met by lookups of this provider so far (unreadable roots included).
    pub fn errors(&self) -> Vec<LibraryError> {
        let mut out: Vec<LibraryError> = self
            .classpath
            .root_errors()
            .into_iter()
            .map(|(id, e)| LibraryError {
                file: self.classpath.root_path(id).display().to_string(),
                message: e.to_string(),
            })
            .collect();
        out.extend(self.errors.lock().iter().cloned());
        out
    }

    pub(crate) fn report(&self, e: LibraryError) {
        self.errors.lock().push(e);
    }

    pub(crate) fn modules(&self) -> &[(RootKey, &'static ModuleMapping)] {
        self.modules.get_or_init(|| {
            let mut out = Vec::new();
            for r in self.classpath.kotlin_modules() {
                let key = (r.root_key, r.path.as_str().into(), self.options);
                let loaded = MODULES.get_or_init(&key, || {
                    let file = root_file(r.root_key, &r.path);
                    let error = |e: &dyn std::fmt::Display| Arc::new(LibraryError { file: file.clone(), message: e.to_string() });
                    let bytes = r.read().map_err(|e| error(&e))?;
                    let mapping = ModuleMapping::parse(&bytes).map_err(|e| error(&e))?;
                    // `loadModuleMapping`: an incompatible module is reported and treated as empty.
                    if !mapping.version.is_compatible(&self.options.metadata_version()) {
                        return Err(Arc::new(LibraryError {
                            file,
                            message: format!(
                                "Module was compiled with an incompatible version of Kotlin. The binary version of its metadata is {}, expected version is {}.",
                                mapping.version,
                                self.options.metadata_version()
                            ),
                        }));
                    }
                    Ok(mapping)
                });
                match loaded {
                    Ok(m) => out.push((r.root_key, m)),
                    Err(e) => self.report((**e).clone()),
                }
            }
            out
        })
    }

    fn module_packages(&self) -> &FxHashSet<FqName> {
        self.module_packages.get_or_init(|| {
            self.modules()
                .iter()
                .flat_map(|(_, m)| m.packages.iter().map(|p| FqName::parse(&p.package_fq_name)))
                .collect()
        })
    }

    /// `JvmPackagePartProviderBase.findPackageParts`: internal names of file facades and multifile
    /// parts, parts of a multifile facade seen in an earlier root skipped.
    pub fn find_package_parts(&self, package: FqName) -> Vec<String> {
        if !self.module_packages().contains(&package) {
            return Vec::new();
        }
        let package_string = package.as_string();
        // `getPackageParts`: parts merged per root, roots in first-appearance order.
        let mut groups: Vec<(RootKey, Vec<(String, Option<String>)>)> = Vec::new();
        for (root, m) in self.modules() {
            let Some(parts) = m.find_package_parts(&package_string) else {
                continue;
            };
            let gi = match groups.iter().position(|(r, _)| r == root) {
                Some(i) => i,
                None => {
                    groups.push((*root, Vec::new()));
                    groups.len() - 1
                }
            };
            let group = &mut groups[gi].1;
            for part in parts.parts() {
                let facade = parts.multifile_facade_name(part).map(str::to_owned);
                match group.iter_mut().find(|(p, _)| p == part) {
                    Some(slot) => slot.1 = facade,
                    None => group.push((part.to_owned(), facade)),
                }
            }
        }
        let mut result: Vec<String> = Vec::new();
        let mut seen: FxHashSet<String> = FxHashSet::default();
        let mut visited_facades: FxHashSet<String> = FxHashSet::default();
        for (_, parts) in &groups {
            for (name, facade) in parts {
                if facade.as_ref().is_none_or(|f| !visited_facades.contains(f))
                    && seen.insert(name.clone())
                {
                    result.push(name.clone());
                }
            }
            visited_facades.extend(parts.iter().filter_map(|(_, f)| f.clone()));
        }
        result
    }

    fn locate(&self, path: &str) -> Option<(RootId, &Root, RootKey)> {
        let id = self.classpath.locate(path)?;
        let root = self.classpath.root(id).ok()?;
        Some((id, root, self.classpath.root_key(id)))
    }

    /// `getPackageParts` (`computePackagePartsInfos`).
    fn package_parts(&self, package: FqName) -> Arc<[&'static PackagePart]> {
        self.package_parts.get_or_compute(package, || {
            let mut out = Vec::new();
            for part in self.find_package_parts(package) {
                let path = format!("{part}.class");
                let Some((_, root, key)) = self.locate(&path) else {
                    continue;
                };
                let loaded = PACKAGE_PARTS.get_or_init(
                    &(key, part.as_str().into(), package, self.options),
                    || {
                        PackagePart::read(root, key, &part, package, self.options).map_err(|e| {
                            Arc::new(LibraryError {
                                file: root_file(key, &path),
                                message: e.0,
                            })
                        })
                    },
                );
                match loaded {
                    Ok(Some(p)) => out.push(p),
                    Ok(None) => {}
                    Err(e) => self.report((**e).clone()),
                }
            }
            out.into()
        })
    }

    /// Loads the class file `internal` of the first root that has it.
    fn class_file(&self, internal: &str, class_id: ClassId) -> Option<&'static ClassFileLoad> {
        let path = format!("{internal}.class");
        let (_, root, key) = self.locate(&path)?;
        let options = self.options;
        let loaded = CLASS_FILES.get_or_init(&(key, internal.into(), options), || {
            load_class_file(root, key, internal, class_id, options).map_err(|e| {
                Arc::new(LibraryError {
                    file: root_file(key, &path),
                    message: e.0,
                })
            })
        });
        match loaded {
            Ok(l) => Some(l),
            Err(e) => {
                self.report((**e).clone());
                None
            }
        }
    }

    /// `getClass`.
    fn get_class(&self, class_id: ClassId) -> Option<ClassSymbol> {
        if class_id.is_local() {
            return None;
        }
        let outermost = class_id.outermost();
        if outermost != class_id {
            // Load the outermost class first: nested classes are deserialized with it.
            match self.class_file(&internal_name(outermost), outermost)? {
                ClassFileLoad::Kotlin(l) => {
                    if let Some(&s) = l.nested.get(&class_id) {
                        return (!matches!(
                            s.data().like,
                            ktrs_sema::symbols::ClassLikeKind::TypeAlias
                        ))
                        .then_some(s);
                    }
                }
                ClassFileLoad::Java => {
                    return self
                        .java
                        .as_ref()?
                        .find_java_class(&self.classpath, class_id)
                }
                ClassFileLoad::NotAClass => return None,
            }
        }
        match self.class_file(&internal_name(class_id), class_id)? {
            ClassFileLoad::Kotlin(l) => Some(l.symbol),
            ClassFileLoad::Java if outermost == class_id => self
                .java
                .as_ref()?
                .find_java_class(&self.classpath, class_id),
            ClassFileLoad::Java | ClassFileLoad::NotAClass => None,
        }
    }

    /// `getTypeAlias`.
    fn get_type_alias(&self, class_id: ClassId) -> Option<ClassSymbol> {
        if let Some(outer) = class_id.outer() {
            let _ = outer;
            let outermost = class_id.outermost();
            if let ClassFileLoad::Kotlin(l) =
                self.class_file(&internal_name(outermost), outermost)?
            {
                return l.nested.get(&class_id).copied().filter(|s| {
                    matches!(s.data().like, ktrs_sema::symbols::ClassLikeKind::TypeAlias)
                });
            }
            return None;
        }
        if !self.module_packages().contains(&class_id.package()) {
            return None;
        }
        for part in self.package_parts(class_id.package()).iter() {
            match part.type_alias(class_id) {
                None => continue,
                Some(Ok(s)) => return Some(s),
                Some(Err(e)) => {
                    self.report(e);
                    return None;
                }
            }
        }
        None
    }

    /// Names of the top-level callables of `package` (`computeTopLevelCallableNames`).
    pub fn top_level_callable_names(&self, package: FqName) -> FxHashSet<Name> {
        self.package_parts(package)
            .iter()
            .flat_map(|p| p.callable_names())
            .collect()
    }
}

impl SymbolProvider for JvmLibraryProvider {
    fn jdk_module_of_package(&self, root: u32, package: &str) -> Option<(String, bool)> {
        let (id, image, module) = self.classpath.package_module(package)?;
        // `root` is the key of the root (`Origin::Java { root }`), not its index in this classpath.
        if self.classpath.root_key(id).0 != root {
            return None;
        }
        let exported = image
            .is_package_exported(package, None)
            .unwrap_or_else(|e| panic!("module descriptor of {module} in the JDK image: {e}"))
            .unwrap_or(true);
        Some((module.to_string(), exported))
    }

    fn class_annotations(
        &self,
        id: ClassId,
    ) -> Option<&'static [ktrs_sema::symbols::AnnotationValue]> {
        // Match class lookup's outermost-class gate: nested Kotlin declarations are
        // supplied by metadata, even when a separate nested class file exists.
        let outermost = id.outermost();
        if !id.is_local() && matches!(self.class_file(&internal_name(outermost), outermost), Some(ClassFileLoad::Java)) {
            if let Some(annotations) = self.java.as_ref().and_then(|java| java.find_java_class_annotations(&self.classpath, id)) {
                return Some(annotations);
            }
        }
        self.class_like(id)
            .map(|c| c.data().annotations.get().map_or(&[][..], |a| &a[..]))
    }

    fn class_like(&self, id: ClassId) -> Option<ClassSymbol> {
        let found = self.class_like_cached(id);
        // The cache holds identities, and a recursive request made while a Java header is being
        // completed publishes the class before its header is: every lookup asks the finder again,
        // so the header is complete or in progress on this thread, never on another one.
        if let (Some(c), Some(java)) = (found, self.java.as_ref()) {
            if matches!(c.data().origin, ktrs_sema::symbols::Origin::Java { .. })
                && c.data().supertypes.get().is_none()
            {
                let completed = java.find_java_class(&self.classpath, id);
                assert_eq!(completed, found, "Java class {} changed identity", id.as_string());
            }
        }
        found
    }

    fn top_level_callables(&self, package: FqName, name: Name, out: &mut Callables) {
        if !self.module_packages().contains(&package) {
            return;
        }
        let found = self.callables.get_or_compute((package, name), || {
            let parts = self.package_parts(package);
            let mut v = Vec::new();
            for p in parts.iter() {
                match p.functions(name) {
                    Ok(s) => v.extend_from_slice(s),
                    Err(e) => self.report(e),
                }
            }
            for p in parts.iter() {
                match p.properties(name) {
                    Ok(s) => v.extend_from_slice(s),
                    Err(e) => self.report(e),
                }
            }
            v.into()
        });
        out.extend(found.iter().copied());
    }

    fn has_package(&self, package: FqName) -> bool {
        self.classpath
            .has_package(&package.as_string().replace('.', "/"))
            || !self.find_package_parts(package).is_empty()
    }
}

impl JvmLibraryProvider {
    fn class_like_cached(&self, id: ClassId) -> Option<ClassSymbol> {
        self.classes.get_or_compute(id, || {
            let class = self.get_class(id);
            // Classes win over type aliases, except an `expect class` (KT-65840).
            if let Some(c) = class {
                if !c
                    .data()
                    .status
                    .get()
                    .is_some_and(|s| s.has(ktrs_sema::symbols::status_flags::EXPECT))
                {
                    return Some(c);
                }
            }
            self.get_type_alias(id).or(class)
        })
    }
}
