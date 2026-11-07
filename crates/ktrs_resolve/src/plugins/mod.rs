//! Compiler plugin support: the FIR extension points that the emulated plugins use and their
//! registration per session.
//!
//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/extensions/
//! {FirExtensionRegistrar, FirExtensionService, FirDeclarationGenerationExtension,
//! FirSupertypeGenerationExtension, FirStatusTransformerExtension,
//! FirRegisteredPluginAnnotations}.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust; only the parts the emulated plugins need.
//!
//! # Plugins
//!
//! A session knows the plugins of its compilation (`ktrs_project::Session::plugins`, detected
//! from the plugin classpath, and `plugin_options`); [`PluginConfig`] parses them the way the
//! plugins' `CommandLineProcessor`s/`CompilerPluginRegistrar`s do, and [`SessionPlugins::new`]
//! registers the extensions (`FirExtensionRegistrar.configurePlugin`):
//!
//! - kotlinx.serialization: [`serialization::SerializationFirResolveExtension`] (declaration
//!   generation: companion `serializer()`, generated companions, `$serializer`);
//! - all-open (incl. the `spring`/`jpa`/... presets): [`allopen::FirAllOpenStatusTransformer`];
//! - no-arg: only the predicate service (see [`noarg`]).
//!
//! # Phases
//!
//! - COMPILER_REQUIRED_ANNOTATIONS: annotation types of source classes are resolved on demand
//!   with the file's importing scopes ([`predicates`]), cached per declaring session.
//! - COMPANION_GENERATION and declaration generation: [`generation::run_generation_phase`] runs
//!   after IMPORTS and before SUPERTYPES. Upstream generates members lazily when a declared
//!   scope is built (`FirGeneratedMemberDeclarationsStorage`); here everything a class gets is
//!   generated eagerly in that phase and published in `ClassData::generated` (members of source
//!   classes) or in the generated classes' `members`, so that every reader of declared members
//!   sees it. Generated nested classes are found by the session provider right after the
//!   sources (`FirExtensionDeclarationsSymbolProvider`).
//! - STATUS: status transformers adjust the raw status of source declarations
//!   ([`SessionPlugins::transform_status`], called by the STATUS phase through `ScopeEnv`).
//!
//! Supertype generation (`FirSupertypeGenerationExtension`) is only used on the JVM by
//! kotlinx.serialization for `@Serializer(forClass = ...)` external serializers, which are not
//! emulated yet (see [`serialization`]).

pub mod allopen;
pub mod builders;
pub mod generation;
pub mod noarg;
pub mod predicates;
pub mod serialization;

#[cfg(test)]
mod tests;

use ktrs_project::KnownPlugin;
use ktrs_sema::hir::Modality;
use ktrs_sema::name::{FqName, Name};
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol, SessionId};

use crate::member_scopes::concurrent::ShardedMap;
use crate::session::Resolver;

pub use predicates::{CompilerRequiredAnnotation, DeclarationPredicate};

/// `GeneratedDeclarationKey`s: the `plugin` of `Origin::Plugin`.
pub mod keys {
    /// `SerializationPluginKey`.
    pub const SERIALIZATION: u16 = 1;
}

// ----------------------------------------------------------------------------- configuration

/// Plugin ids of the `-P plugin:<id>:<option>=<value>` options.
const ALLOPEN_PLUGIN_ID: &str = "org.jetbrains.kotlin.allopen";
const NOARG_PLUGIN_ID: &str = "org.jetbrains.kotlin.noarg";

/// The configuration of the emulated plugins of one compilation (`CompilerConfiguration` keys
/// set by the plugins' command line processors).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginConfig {
    /// kotlinx.serialization is on the plugin classpath.
    pub serialization: bool,
    /// all-open annotations (`annotation` options plus the annotations of `preset`s); the plugin
    /// is registered only when non-empty (`AllOpenComponentRegistrar`).
    pub all_open_annotations: Vec<FqName>,
    /// no-arg annotations, likewise (`NoArgComponentRegistrar`).
    pub no_arg_annotations: Vec<FqName>,
}

impl PluginConfig {
    /// Parses the plugin options of a compilation (`plugin:<pluginId>:<name>=<value>`, as the
    /// Kotlin Gradle plugin passes them) for the plugins that are on the plugin classpath.
    pub fn from_project(plugins: &[KnownPlugin], options: &[String]) -> Result<PluginConfig, String> {
        let mut config = PluginConfig { serialization: plugins.contains(&KnownPlugin::KotlinxSerialization), ..PluginConfig::default() };
        let all_open = plugins.contains(&KnownPlugin::AllOpen);
        let no_arg = plugins.contains(&KnownPlugin::NoArg);
        for option in options {
            let rest = option.strip_prefix("plugin:").ok_or_else(|| format!("malformed compiler plugin option {option:?}"))?;
            let (plugin_id, assignment) = rest.split_once(':').ok_or_else(|| format!("malformed compiler plugin option {option:?}"))?;
            let (name, value) = assignment.split_once('=').ok_or_else(|| format!("malformed compiler plugin option {option:?}"))?;
            match plugin_id {
                ALLOPEN_PLUGIN_ID if all_open => match name {
                    // `AllOpenCommandLineProcessor`: ANNOTATION_OPTION, PRESET_OPTION.
                    "annotation" => config.all_open_annotations.push(FqName::parse(value)),
                    "preset" => config.all_open_annotations.extend(allopen::preset(value).iter().map(|a| FqName::parse(a))),
                    _ => return Err(format!("unknown option {name:?} of {ALLOPEN_PLUGIN_ID}")),
                },
                NOARG_PLUGIN_ID if no_arg => match name {
                    // `NoArgCommandLineProcessor`: ANNOTATION_OPTION, PRESET_OPTION, INVOKE_INITIALIZERS_OPTION.
                    "annotation" => config.no_arg_annotations.push(FqName::parse(value)),
                    "preset" => config.no_arg_annotations.extend(noarg::preset(value).iter().map(|a| FqName::parse(a))),
                    "invokeInitializers" => {}
                    _ => return Err(format!("unknown option {name:?} of {NOARG_PLUGIN_ID}")),
                },
                // Options of plugins that are not emulated (or not on the classpath).
                _ => {}
            }
        }
        Ok(config)
    }
}

// ----------------------------------------------------------------------------- extension points

/// The use-site of an extension call: the session whose extensions run and the resolver.
#[derive(Clone, Copy)]
pub struct PluginContext<'a> {
    pub r: &'a Resolver,
    pub session: SessionId,
}

impl<'a> PluginContext<'a> {
    pub fn new(r: &'a Resolver, session: SessionId) -> PluginContext<'a> {
        PluginContext { r, session }
    }

    pub fn plugins(&self) -> &'a SessionPlugins {
        &self.r.session(self.session).plugins
    }
}

/// `FirDeclarationGenerationExtension` restricted to member and nested class generation (the
/// emulated plugins generate no top-level declarations).
///
/// A generated nested class is returned without `members`; the framework then asks the same
/// extension (its `ownerGenerator`) for the class's callables and publishes them.
pub trait DeclarationGenerationExtension: Send + Sync {
    /// `FirDeclarationPredicateRegistrar.registerPredicates`.
    fn register_predicates(&self, out: &mut Vec<DeclarationPredicate>);

    /// `getNestedClassifiersNames`.
    fn nested_classifiers_names(&self, _cx: PluginContext<'_>, _class: ClassSymbol) -> Vec<Name> {
        Vec::new()
    }

    /// `generateNestedClassLikeDeclaration`.
    fn generate_nested_class_like_declaration(&self, _cx: PluginContext<'_>, _owner: ClassSymbol, _name: Name) -> Option<ClassSymbol> {
        None
    }

    /// `getCallableNamesForClass` (`<init>` for constructors).
    fn callable_names_for_class(&self, _cx: PluginContext<'_>, _class: ClassSymbol) -> Vec<Name> {
        Vec::new()
    }

    /// `generateFunctions(CallableId(owner, name), context)`.
    fn generate_functions(&self, _cx: PluginContext<'_>, _owner: ClassSymbol, _name: Name) -> Vec<CallableSymbol> {
        Vec::new()
    }

    /// `generateProperties(CallableId(owner, name), context)`.
    fn generate_properties(&self, _cx: PluginContext<'_>, _owner: ClassSymbol, _name: Name) -> Vec<CallableSymbol> {
        Vec::new()
    }

    /// `generateConstructors(context)`.
    fn generate_constructors(&self, _cx: PluginContext<'_>, _owner: ClassSymbol) -> Vec<CallableSymbol> {
        Vec::new()
    }
}

/// A declaration whose status the STATUS phase resolves (`FirStatusTransformerExtension`'s
/// `declaration` argument, reduced to what transformers inspect).
#[derive(Clone, Copy, Debug)]
pub enum StatusTarget {
    /// `FirRegularClass` (source).
    RegularClass(ClassSymbol),
    /// `FirTypeAlias`.
    TypeAlias(ClassSymbol),
    /// A callable declaration (function, property, constructor, enum entry, property accessor,
    /// backing field) of a source file.
    Callable {
        /// `getContainingClassSymbol()` (`None` for top-level declarations).
        containing_class: Option<ClassSymbol>,
        is_static: bool,
        /// For property accessors: the modality of the property's status
        /// (`propertySymbol.fir.status.modality`, resolved before the accessors).
        accessor_property_modality: Option<Option<Modality>>,
    },
}

/// The parts of a raw `FirDeclarationStatus` that transformers change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeclarationStatus {
    /// Declared modality (`null` when not explicit).
    pub modality: Option<Modality>,
    /// `defaultModality` replaced by `copyWithNewDefaults` (`None`: unchanged). Only checkers
    /// (redundant modifiers) look at it.
    pub default_modality: Option<Modality>,
}

/// `FirStatusTransformerExtension`.
pub trait StatusTransformerExtension: Send + Sync {
    fn register_predicates(&self, out: &mut Vec<DeclarationPredicate>);
    fn need_transform_status(&self, cx: PluginContext<'_>, declaration: StatusTarget) -> bool;
    fn transform_status(&self, status: DeclarationStatus, declaration: StatusTarget) -> DeclarationStatus;
}

// ----------------------------------------------------------------------------- session

/// `FirRegisteredPluginAnnotations`: the annotations and meta-annotations of the registered
/// predicates.
#[derive(Default)]
pub struct RegisteredPluginAnnotations {
    pub annotations: Vec<FqName>,
    pub meta_annotations: Vec<FqName>,
}

impl RegisteredPluginAnnotations {
    pub fn is_empty(&self) -> bool {
        self.annotations.is_empty() && self.meta_annotations.is_empty()
    }
}

/// The extensions of one session (`FirExtensionService`) and the plugin caches of its source
/// declarations.
#[derive(Default)]
pub struct SessionPlugins {
    pub config: PluginConfig,
    pub declaration_generators: Vec<Box<dyn DeclarationGenerationExtension>>,
    pub status_transformers: Vec<Box<dyn StatusTransformerExtension>>,
    pub registered: RegisteredPluginAnnotations,
    /// Annotation classes of this session's source classes resolved at
    /// COMPILER_REQUIRED_ANNOTATIONS time (see [`predicates::resolved_annotations`]).
    pub(crate) annotations: ShardedMap<ClassSymbol, &'static [CompilerRequiredAnnotation]>,
}

impl SessionPlugins {
    /// `FirExtensionRegistrar.configurePlugin` of each configured plugin, then
    /// `FirRegisteredPluginAnnotations.initialize`.
    pub fn new(config: &PluginConfig) -> SessionPlugins {
        let mut p = SessionPlugins { config: config.clone(), ..SessionPlugins::default() };
        if config.serialization {
            p.declaration_generators.push(Box::new(serialization::SerializationFirResolveExtension::default()));
        }
        if !config.all_open_annotations.is_empty() {
            p.status_transformers.push(Box::new(allopen::FirAllOpenStatusTransformer::new(config.all_open_annotations.clone())));
        }
        let mut predicates = Vec::new();
        for g in &p.declaration_generators {
            g.register_predicates(&mut predicates);
        }
        for t in &p.status_transformers {
            t.register_predicates(&mut predicates);
        }
        if !config.no_arg_annotations.is_empty() {
            predicates.push(noarg::predicate(&config.no_arg_annotations));
        }
        for pr in &predicates {
            pr.collect(&mut p.registered.annotations, &mut p.registered.meta_annotations);
        }
        p
    }

    pub fn is_empty(&self) -> bool {
        self.declaration_generators.is_empty() && self.status_transformers.is_empty() && self.registered.is_empty()
    }

    /// `FirStatusResolver.applyExtensionTransformers`: folds the status transformers that want
    /// to transform `declaration` over its raw status.
    pub fn transform_status(&self, cx: PluginContext<'_>, declaration: StatusTarget, status: DeclarationStatus) -> DeclarationStatus {
        self.status_transformers
            .iter()
            .fold(status, |acc, t| if t.need_transform_status(cx, declaration) { t.transform_status(acc, declaration) } else { acc })
    }
}

/// The status transformers of `session` applied to a source declaration (the `ScopeEnv` hook of
/// the STATUS phase).
pub fn transform_status(r: &Resolver, session: SessionId, declaration: StatusTarget, status: DeclarationStatus) -> DeclarationStatus {
    let plugins = &r.session(session).plugins;
    if plugins.status_transformers.is_empty() {
        return status;
    }
    plugins.transform_status(PluginContext::new(r, session), declaration, status)
}
