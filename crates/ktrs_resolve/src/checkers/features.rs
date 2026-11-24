//! Language features consulted by checkers.
//!
//! The entries are `org.jetbrains.kotlin.config.LanguageFeature` names and `sinceVersion`s from
//! core/language.version-settings/src/org/jetbrains/kotlin/config/LanguageVersionSettings.kt of
//! the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust. They are kept here rather
//! than in `typesystem::LanguageFeature` because only checkers read them.

use ktrs_sema::typesystem::LanguageVersion;

use crate::session::LanguageVersionSettings;

/// A language feature read by checkers: upstream name and `sinceVersion` (`None`: not enabled
/// by default).
#[derive(Clone, Copy, Debug)]
pub struct Feature {
    pub name: &'static str,
    pub since: Option<LanguageVersion>,
}

macro_rules! features {
    ($($id:ident = $since:expr,)*) => {
        $(
            #[allow(non_upper_case_globals)]
            pub const $id: Feature = Feature { name: stringify!($id), since: $since };
        )*
        /// Every feature checkers read (checked against Kotlin 2.4.21 by
        /// `crates/ktrs_resolve/tests/language_features.rs`).
        pub const ALL: &[Feature] = &[$($id,)*];
    };
}

const V2_0: Option<LanguageVersion> = Some(LanguageVersion::KOTLIN_2_0);
const V2_1: Option<LanguageVersion> = Some(LanguageVersion::KOTLIN_2_1);
const V2_2: Option<LanguageVersion> = Some(LanguageVersion::KOTLIN_2_2);
const V2_3: Option<LanguageVersion> = Some(LanguageVersion::KOTLIN_2_3);
const V2_4: Option<LanguageVersion> = Some(LanguageVersion::KOTLIN_2_4);
const V2_5: Option<LanguageVersion> = Some(LanguageVersion::KOTLIN_2_5);
const V2_6: Option<LanguageVersion> = Some(LanguageVersion::KOTLIN_2_6);

features! {
    DataClassCopyRespectsConstructorVisibility = None,
    DontIgnoreUpperBoundViolatedOnImplicitArguments = V2_5,
    ProperSupportOfInnerClassesInCallableReferenceLHS = V2_5,
    ProhibitCallableReferencesToStaticsWithTypeArgumentsOrNullMarkInLhs = None,
    EnableDfaWarningsInK2 = V2_3,
    ReportExposedTypeForMoreCasesOfTypeParameterBounds = V2_2,
    ReportExposedTypeForInternalTypeParameterBounds = V2_3,
    AllowCheckForErasedTypesInContracts = V2_3,
    ReportErrorsForComparisonOperators = None,
    ProhibitInlineModifierOnPrimaryConstructorParameters = V2_1,
    ProperUninitializedEnumEntryAccessAnalysis = V2_1,
    LocalVariableTargetedAnnotationOnDestructuring = V2_4,
    ForbidInlineEnumEntries = V2_4,
    ForbidExternalEnumEntriesAndPrimaryConstructorProperties = V2_5,
    NoDeprecationOnImportStatements = V2_4,
    ReportDeprecatedCompanionInDelegation = V2_5,
    ReportOptInUsageOnCompanionObjectAccesses = V2_4,
    ForbidArrayOfNothingInLhsOfClassLiteral = V2_5,
    NestedTypeAliases = V2_3,
    LocalTypeAliases = None,
    ProhibitJavaClassInheritingPrivateKotlinClass = V2_1,
    ReferencesToSyntheticJavaProperties = None,
    CheckOptInOnPureEnumEntries = V2_4,
    MultiPlatformProjects = None,
    CompanionBlocksAndExtensions = None,
    FullValueClasses = None,
    ForbidInitializationBeforeDeclarationInAnonymous = V2_4,
    ProhibitOpenValDeferredInitialization = V2_0,
    ProhibitMissedMustBeInitializedWhenThereIsNoPrimaryConstructor = V2_0,
    FunctionalTypeWithExtensionAsSupertype = None,
    ForbidAliasedRepeatedAnnotationsOnExpressionsInMultiplatform = V2_5,
    AnnotationDefaultTargetMigrationWarning = V2_2,
    PropertyParamAnnotationDefaultTargetMode = V2_4,
    ProhibitFunctionCallsInDefaultParametersOfInline = V2_4,
    ForbidJvmAnnotationsOnAnnotationParameters = V2_2,
    ForbidFieldAnnotationsOnAnnotationParameters = V2_2,
    AllowReturnInExpressionBodyWithExplicitType = V2_3,
    ForbidReturnInExpressionBodyWithoutExplicitTypeEdgeCases = V2_5,
    ReportReificationProblemsInDnnAndFlexible = V2_6,
    NullableNothingInReifiedPosition = V2_1,
    CollectionLiteralsBasedAnnotationResolution = None,
    ConditionImpliesReturnsContracts = V2_3,
    HoldsInContracts = V2_3,
    ForbidPrivateToThisUnboundCallableReferences = V2_4,
    ForbidClassLiteralWithPotentiallyNullableReifiedLhs = V2_4,
    ForbidUselessTypeArgumentsIn25 = V2_5,
    ForbidUsingExpressionTypesWithInaccessibleContent = V2_2,
    ForbidTypeAliasWithMissingDependencyType = V2_4,
    AllowEagerSupertypeAccessibilityChecks = V2_5,
    ForbidLambdaParameterWithMissingDependencyType = V2_1,
    ContextParameters = V2_4,
    ContextReceivers = None,
    CallableReferencesToContextual = None,
    ReportDeprecationsOfClassifiersInImplicitInvokes = V2_5,
    ReportDeprecationsOfOuterImportedClasses = V2_5,
    AllowAnnotationsOnArgumentsOfAnnotations = V2_5,
    FixedUninitializedEnumCompanionCheck = V2_4,
    AllowAnyAsAnActualTypeForExpectInterface = None,
    AllowContractsOnPropertyAccessors = V2_3,
    AllowContractsOnSomeOperators = V2_3,
    ProperFieldAccessGenerationForFieldAccessShadowedByKotlinProperty = None,
    ProhibitUseSiteGetTargetAnnotations = V2_0,
    AnnotationAllUseSiteTarget = V2_4,
    AllowReturnsResultOfContract = V2_5,
    AllowAccessToProtectedFieldFromSuperCompanion = V2_1,
}

/// `languageVersionSettings.supportsFeature(feature)`.
pub fn supports(settings: &LanguageVersionSettings, f: Feature) -> bool {
    if let Some(on) = settings.explicit_features.get(f.name) {
        return *on;
    }
    f.since.is_some_and(|since| since <= settings.language_version)
}
