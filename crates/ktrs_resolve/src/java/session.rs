//! The session a Java class is converted and enhanced in (`FirSession` as `FirJavaFacade` and
//! `FirSignatureEnhancement` see it), and the type environment Java code runs the type system
//! with.
//!
//! - Binary Java classes belong to the library session of the classpath that loaded them
//!   ([`LibraryJavaSession`]: the classpath's `JvmClassFileBasedSymbolProvider`, the built-ins and
//!   the synthetic function interfaces, as `FirJvmSessionFactory.createLibrarySession`).
//! - Java source classes belong to the source session of their module (implemented by the
//!   resolve session).
//!
//! [`JavaAwareEnv`] wraps a session's [`TypeEnv`]: while a Java class header is being computed on
//! the current thread, its type parameters only have their first-round bounds and the class has
//! no published supertypes yet; the wrapper serves those partial values (upstream observes the
//! same states through `FirJavaTypeParameter.boundsEnhancementState`).

use std::sync::{Arc, OnceLock};

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_sema::name::ClassId;
use ktrs_sema::symbols::{ClassLikeKind, ClassSymbol, TypeParamOwner};
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId};
use ktrs_sema::typesystem::supertypes_cache::CorrespondingSupertypesCache;
use ktrs_sema::typesystem::type_utils::{standard_types, with_arguments};
use ktrs_sema::typesystem::{ClassInfo, LanguageFeature, LanguageVersion, TypeContext, TypeEnv};

use super::enhancement::state::JavaTypeEnhancementState;
use super::facade;
use crate::providers::SymbolProvider;

/// `LanguageFeature`s the Java facade and enhancement branch on (upstream entry names).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum JavaLanguageFeature {
    /// `javaTypeUtils.enhanceInflexibleType` (`convertNestedErrorsToWarnings`).
    SupportJavaErrorEnhancementOfArgumentsOfWarningLevelEnhanced,
    /// `FirAnnotationTypeQualifierResolver.extractDefaultQualifiers` (package-info annotations).
    CheckPackageInfoNullnessAnnotations,
    /// Synthetic properties without a Java getter in the hierarchy.
    ForbidSyntheticPropertiesWithoutBaseJavaGetter,
    /// `JavaSamConversionEqualsHashCode` (off by default).
    JavaSamConversionEqualsHashCode,
    /// `FirSyntheticPropertiesScope.computeGetterCompatibility`.
    DontCreateSyntheticPropertiesWithoutBaseJavaGetter,
}

impl JavaLanguageFeature {
    pub const ALL: &'static [JavaLanguageFeature] = &[
        Self::SupportJavaErrorEnhancementOfArgumentsOfWarningLevelEnhanced,
        Self::CheckPackageInfoNullnessAnnotations,
        Self::ForbidSyntheticPropertiesWithoutBaseJavaGetter,
        Self::JavaSamConversionEqualsHashCode,
        Self::DontCreateSyntheticPropertiesWithoutBaseJavaGetter,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::SupportJavaErrorEnhancementOfArgumentsOfWarningLevelEnhanced => "SupportJavaErrorEnhancementOfArgumentsOfWarningLevelEnhanced",
            Self::CheckPackageInfoNullnessAnnotations => "CheckPackageInfoNullnessAnnotations",
            Self::ForbidSyntheticPropertiesWithoutBaseJavaGetter => "ForbidSyntheticPropertiesWithoutBaseJavaGetter",
            Self::JavaSamConversionEqualsHashCode => "JavaSamConversionEqualsHashCode",
            Self::DontCreateSyntheticPropertiesWithoutBaseJavaGetter => "DontCreateSyntheticPropertiesWithoutBaseJavaGetter",
        }
    }

    /// `sinceVersion` (`None`: not enabled by default).
    pub fn since_version(self) -> Option<LanguageVersion> {
        Some(match self {
            Self::SupportJavaErrorEnhancementOfArgumentsOfWarningLevelEnhanced => LanguageVersion::KOTLIN_2_1,
            Self::CheckPackageInfoNullnessAnnotations => LanguageVersion::KOTLIN_2_4,
            Self::ForbidSyntheticPropertiesWithoutBaseJavaGetter => LanguageVersion::KOTLIN_2_2,
            Self::DontCreateSyntheticPropertiesWithoutBaseJavaGetter => LanguageVersion::KOTLIN_2_4,
            Self::JavaSamConversionEqualsHashCode => return None,
        })
    }
}

/// The language settings Java loading depends on (`languageVersionSettings` + the
/// `javaTypeEnhancementState` analysis flag).
#[derive(Clone, Debug)]
pub struct JavaLanguageSettings {
    pub language_version: LanguageVersion,
    /// Explicit `-XXLanguage:±Feature` flags by upstream name.
    pub explicit_features: FxHashMap<String, bool>,
    pub enhancement_state: JavaTypeEnhancementState,
}

impl JavaLanguageSettings {
    /// Defaults for a language version (`JavaTypeEnhancementState.getDefault(languageVersion)`).
    pub fn new(language_version: LanguageVersion) -> JavaLanguageSettings {
        JavaLanguageSettings {
            language_version,
            explicit_features: FxHashMap::default(),
            enhancement_state: JavaTypeEnhancementState::default_for(language_version),
        }
    }

    pub fn supports(&self, feature: JavaLanguageFeature) -> bool {
        if let Some(on) = self.explicit_features.get(feature.name()) {
            return *on;
        }
        feature.since_version().is_some_and(|v| v <= self.language_version)
    }

    pub fn supports_type_system_feature(&self, feature: LanguageFeature) -> bool {
        if let Some(on) = self.explicit_features.get(&format!("{feature:?}")) {
            return *on;
        }
        feature.is_enabled_by_default(self.language_version)
    }
}

impl Default for JavaLanguageSettings {
    /// `LanguageVersion.LATEST_STABLE` of the ported compiler.
    fn default() -> Self {
        JavaLanguageSettings::new(LanguageVersion::LATEST_STABLE)
    }
}

/// The `FirSession` Java declarations are loaded and enhanced in.
pub trait JavaSession: Send + Sync {
    /// `symbolProvider.getClassLikeSymbolByClassId`.
    fn class_symbol(&self, id: ClassId) -> Option<ClassSymbol>;
    /// Lookup declaration annotations independently of the class's enhanced header.
    fn class_annotations(
        &self,
        id: ClassId,
    ) -> Option<&'static [ktrs_sema::symbols::AnnotationValue] >;
    /// The session's type environment (`session.typeContext`). Java code uses it through
    /// [`JavaAwareEnv`].
    fn type_env(&self) -> &dyn TypeEnv;
    fn settings(&self) -> &JavaLanguageSettings;
}

/// A session's [`TypeEnv`] that knows about Java class headers in progress (see the module
/// docs). Everything else is delegated.
#[derive(Clone, Copy)]
pub struct JavaAwareEnv<'a> {
    pub session: &'a dyn JavaSession,
}

impl<'a> JavaAwareEnv<'a> {
    pub fn new(session: &'a dyn JavaSession) -> JavaAwareEnv<'a> {
        JavaAwareEnv { session }
    }

    pub fn ctx(&self) -> TypeContext<'_> {
        TypeContext::new(self)
    }
}

impl TypeEnv for JavaAwareEnv<'_> {
    fn class_info(&self, class: ClassId) -> Option<ClassInfo> {
        self.session.type_env().class_info(class)
    }

    fn class_type_parameters(&self, class: ClassId) -> &'static [TypeParamId] {
        self.session.type_env().class_type_parameters(class)
    }

    fn class_supertypes(&self, class: ClassId) -> Option<&'static [TypeId]> {
        if let Some(sym) = self.session.class_symbol(class) {
            if sym.data().origin.is_java() && sym.data().supertypes.get().is_none() {
                return Some(facade::supertypes_or_partial(sym));
            }
        }
        self.session.type_env().class_supertypes(class)
    }

    fn expand_type_alias(&self, ty: TypeId) -> Option<TypeId> {
        self.session.type_env().expand_type_alias(ty)
    }

    fn type_parameter_bounds(&self, param: TypeParamId) -> &'static [TypeId] {
        match param.data().bounds.get() {
            Some(b) => b,
            None => facade::type_parameter_bounds_or_partial(param),
        }
    }

    fn supports_feature(&self, feature: LanguageFeature) -> bool {
        self.session.type_env().supports_feature(feature)
    }

    fn corresponding_supertypes_cache(&self) -> &CorrespondingSupertypesCache {
        self.session.type_env().corresponding_supertypes_cache()
    }
}

// ----------------------------------------------------------------------------- library session

/// The library session of one classpath (`FirJvmSessionFactory.createLibrarySession`): the
/// classpath's Kotlin/Java class file provider, the built-ins, and the synthetic function
/// interfaces (whatever providers the caller binds, in that order). Providers are bound after construction because the class file provider itself
/// calls back into the Java facade of this session.
pub struct LibraryJavaSession {
    providers: OnceLock<Vec<Arc<dyn SymbolProvider>>>,
    settings: JavaLanguageSettings,
    supertypes_cache: CorrespondingSupertypesCache,
}

impl LibraryJavaSession {
    pub fn new(settings: JavaLanguageSettings) -> LibraryJavaSession {
        LibraryJavaSession {
            providers: OnceLock::new(),
            settings,
            supertypes_cache: CorrespondingSupertypesCache::new(),
        }
    }

    /// Binds the providers (in lookup order). Panics when called twice.
    pub fn bind(&self, providers: Vec<Arc<dyn SymbolProvider>>) {
        if self.providers.set(providers).is_err() {
            panic!("library Java session bound twice");
        }
    }

    fn providers(&self) -> &[Arc<dyn SymbolProvider>] {
        self.providers.get().expect("library Java session used before its providers were bound")
    }
}

impl JavaSession for LibraryJavaSession {
    fn class_annotations(
        &self,
        id: ClassId,
    ) -> Option<&'static [ktrs_sema::symbols::AnnotationValue]> {
        self.providers()
            .iter()
            .find_map(|p| p.class_annotations(id))
    }

    fn class_symbol(&self, id: ClassId) -> Option<ClassSymbol> {
        self.providers().iter().find_map(|p| p.class_like(id))
    }

    fn type_env(&self) -> &dyn TypeEnv {
        self
    }

    fn settings(&self) -> &JavaLanguageSettings {
        &self.settings
    }
}

impl TypeEnv for LibraryJavaSession {
    fn class_info(&self, class: ClassId) -> Option<ClassInfo> {
        let sym = self.class_symbol(class)?;
        let status = *sym.data().status.get()?;
        Some(ClassInfo {
            like: sym.data().like,
            status,
        })
    }

    fn class_type_parameters(&self, class: ClassId) -> &'static [TypeParamId] {
        match self.class_symbol(class) {
            Some(sym) => &sym.data().type_parameters,
            None => &[],
        }
    }

    fn class_supertypes(&self, class: ClassId) -> Option<&'static [TypeId]> {
        let sym = self.class_symbol(class)?;
        if sym.data().like == ClassLikeKind::TypeAlias {
            let e = *sym.data().alias_expansion.get()?;
            return Some(Box::leak(Box::new([e])));
        }
        match sym.data().supertypes.get() {
            Some(s) => Some(s),
            None if sym.data().origin.is_java() => Some(facade::supertypes_or_partial(sym)),
            // A Kotlin source class seen from Java sources before its SUPERTYPES phase: unknown.
            None => None,
        }
    }

    fn expand_type_alias(&self, ty: TypeId) -> Option<TypeId> {
        expand_type_alias(self, &|id| self.class_symbol(id), ty)
    }

    fn type_parameter_bounds(&self, param: TypeParamId) -> &'static [TypeId] {
        match param.data().bounds.get() {
            Some(b) => b,
            None => facade::type_parameter_bounds_or_partial(param),
        }
    }

    fn supports_feature(&self, feature: LanguageFeature) -> bool {
        self.settings.supports_type_system_feature(feature)
    }

    fn corresponding_supertypes_cache(&self) -> &CorrespondingSupertypesCache {
        &self.supertypes_cache
    }
}

/// `fullyExpandedType` for binary type aliases (whose expansions are deserialized): the
/// recursive expansion with the alias arguments substituted, the use-site nullability applied
/// and the abbreviation recorded.
pub fn expand_type_alias(env: &dyn TypeEnv, lookup: &dyn Fn(ClassId) -> Option<ClassSymbol>, ty: TypeId) -> Option<TypeId> {
    let TypeKind::Class { class, args, nullable } = ty.kind() else {
        return None;
    };
    let sym = lookup(*class)?;
    if sym.data().like != ClassLikeKind::TypeAlias {
        return None;
    }
    let expansion = *sym.data().alias_expansion.get()?;
    let ctx = TypeContext::new(env);
    let map: SmallVec<[(TypeParamId, Projection); 4]> = sym.data().type_parameters.iter().copied().zip(args.iter().copied()).collect();
    let substituted = substitute_projections(ctx, &map, expansion);
    let mut result = if *nullable {
        ctx.with_nullability(substituted, true)
    } else {
        substituted
    };
    if let Some(deeper) = expand_type_alias(env, lookup, result) {
        result = deeper;
    }
    let mut attrs = result.attrs().clone();
    attrs.abbreviation = Some(ty);
    Some(result.with_attrs(attrs))
}

fn substitute_projections(ctx: TypeContext<'_>, map: &[(TypeParamId, Projection)], t: TypeId) -> TypeId {
    match t.kind() {
        TypeKind::TypeParameter { param, nullable } => match map.iter().find(|(p, _)| p == param) {
            Some((_, p)) => match p.type_or_none() {
                Some(a) if *nullable => ctx.with_nullability(a, true),
                Some(a) => a,
                None => standard_types().nullable_any,
            },
            None => t,
        },
        TypeKind::Class { args, .. } if !args.is_empty() => {
            let new: SmallVec<[Projection; 4]> = args
                .iter()
                .map(|a| match a.type_or_none() {
                    Some(x) => ktrs_sema::typesystem::type_utils::replace_projection_type(*a, substitute_projections(ctx, map, x)),
                    None => *a,
                })
                .collect();
            with_arguments(t, &new)
        }
        TypeKind::Flexible { .. } => ctx.map_types_or_self(t, false, |b| Some(substitute_projections(ctx, map, b))),
        _ => t,
    }
}

/// Whether a type parameter belongs to a Java class or Java member.
pub fn is_java_type_parameter(param: TypeParamId) -> bool {
    match param.data().owner.get() {
        Some(TypeParamOwner::Class(c)) => c.data().origin.is_java(),
        Some(TypeParamOwner::Callable(c)) => c.data().origin.is_java(),
        _ => false,
    }
}
