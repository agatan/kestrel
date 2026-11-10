//! Java support: a port of compiler/fir/fir-jvm (`org.jetbrains.kotlin.fir.java`) and the shared
//! Java loading code of core/compiler.common.jvm (`org.jetbrains.kotlin.load.java`) of the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.
//!
//! # Module map (upstream → module)
//!
//! - JavaToKotlinClassMap.kt → [`class_map`]
//! - JvmAnnotationNames.kt/.java → [`annotation_names`]
//! - javaAnnotationsMapping.kt, JavaUtils.kt (constants) → [`annotations`]
//! - JavaTypeConversion.kt, MutableJavaTypeParameterStack.kt, raw-type erasure of TypeUtils.kt →
//!   [`type_conversion`]
//! - FirJavaFacade.kt, FirJavaClass.kt, FirJavaTypeParameter.kt, EnumClassUtils.kt → [`facade`]
//! - JavaSymbolProvider.kt, `FirJvmSessionFactory` wiring → [`provider`]
//! - JavaScopeProvider.kt, JavaClassUseSiteMemberScope.kt, JavaClassMembersEnhancementScope.kt,
//!   JavaOverrideChecker.kt, JavaOverridabilityRules.kt, JavaClassStatic*Scope.kt → [`scopes`]
//! - SignatureUtils.kt, JvmBuiltInsSignatures.kt, SpecialGenericSignatures.kt (renamed built-ins),
//!   BuiltinSpecialProperties.kt → [`jvm_signatures`]
//! - JvmMappedScope.kt, JvmMappedScopes.kt, FirJvmPlatformDeclarationFilter.kt → [`mapped`]
//! - FirSamResolver.kt (SAM interface detection) → [`sam`]
//! - JavaClassUseSiteMemberScope.kt (functions), JavaScopeUtils.kt → [`special`]
//! - Synthetics.kt (`FirSyntheticPropertiesScope`), propertiesConventionUtil.kt → [`synthetic`]
//! - Kotlin classes seen from Java sources (`ExternalClassProvider`) → [`external`]
//! - the `FirSession` Java code runs in, `JavaTypeEnhancementState` flags → [`session`]
//! - enhancement: JavaTypeEnhancementState.kt & co. → [`enhancement::state`]; typeQualifiers.kt,
//!   typeEnhancementUtils.kt, JavaDefaultQualifiers.kt → [`enhancement::qualifiers`];
//!   AbstractAnnotationTypeQualifierResolver.kt, FirAnnotationTypeQualifierResolver.kt →
//!   [`enhancement::qualifier_resolver`]; AbstractSignatureParts.kt → [`enhancement::signature_parts`];
//!   javaTypeUtils.kt → [`enhancement::type_enhancement`]; predefinedEnhancementInfo.kt →
//!   [`enhancement::predefined`]; SignatureEnhancement.kt → [`enhancement::signature`];
//!   OperatorFunctionChecks.kt → [`crate::operator_checks`]

#![allow(clippy::type_complexity, clippy::too_many_arguments)]

pub mod annotation_names;
pub mod annotations;
pub mod class_map;
pub mod enhancement;
pub mod external;
pub mod facade;
pub mod jvm_signatures;
pub mod mapped;
pub mod provider;
pub mod raw_scope;
pub mod sam;
pub mod scopes;
pub mod session;
pub mod special;
pub mod synthetic;
pub mod type_conversion;
