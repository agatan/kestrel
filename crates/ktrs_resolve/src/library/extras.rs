//! Deserialized data that `ktrs_sema::symbols` has no field for yet, kept in process-wide side
//! tables keyed by symbol (see the module docs of `library` for the fields that should move into
//! `ClassData` / `CallableData` / `TypeParamData`).

use std::sync::{Arc, LazyLock};

use ktrs_jvm::metadata::MetadataVersion;
use ktrs_jvm::RootKey;
use ktrs_sema::name::Name;
use ktrs_sema::symbols::{AnnotationValue, CallableSymbol, ClassSymbol};
use ktrs_sema::types::{TypeId, TypeParamId};

use super::cache::SideTable;
use crate::dfa::contracts::ResolvedContract;

/// Where a library declaration came from: `KotlinJvmBinarySourceElement` (classes) /
/// `JvmPackagePartSource` (top-level callables and type aliases). Checkers use it for
/// incompatible/pre-release/unstable binary diagnostics and JVM names.
#[derive(Debug)]
pub struct ContainerSource {
    pub root: RootKey,
    /// JVM internal name of the class file (`kotlin/collections/CollectionsKt___CollectionsKt`).
    pub internal_name: Box<str>,
    /// Multifile facade internal name for multifile class parts (`kotlin/collections/CollectionsKt`).
    pub facade_internal_name: Option<Box<str>>,
    pub metadata_version: MetadataVersion,
    /// `incompatibility != null`: the metadata version is not compatible with the language version.
    pub is_incompatible: bool,
    /// `KotlinClassHeader.isPreRelease` (whether it makes the class invisible depends on the
    /// compiler/language settings, decided by the checker).
    pub is_pre_release: bool,
    /// `KotlinClassHeader.isUnstableJvmIrBinary`.
    pub is_unstable_jvm_ir_binary: bool,
}

/// `ValueClassRepresentation`.
#[derive(Debug, Clone)]
pub enum ValueClassRepresentation {
    /// `InlineClassRepresentation(underlyingPropertyName, underlyingType)`.
    Inline {
        underlying_property_name: Name,
        underlying_type: TypeId,
    },
    /// `FullValueClassRepresentation(fields)`; `None` for abstract/sealed value classes.
    Full {
        fields: Option<Box<[(Name, TypeId)]>>,
    },
}

/// `ReturnValueStatus` (`@MustUseReturnValue` / `@IgnorableReturnValue` support).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReturnValueStatus {
    Unspecified,
    MustUse,
    ExplicitlyIgnorable,
}

#[derive(Debug, Default)]
pub struct ClassExtras {
    pub container: Option<Arc<ContainerSource>>,
    /// `moduleName` (JvmProtoBuf.classModuleName): the module the class was compiled in, for
    /// `internal` visibility across binary modules.
    pub module_name: Option<Box<str>>,
    pub value_class: Option<ValueClassRepresentation>,
    /// Legacy context receivers of the class (`contextParameters`).
    pub context_receivers: Box<[TypeId]>,
    /// `isNewPlaceForBodyGeneration` (`-Xjvm-default` mode of the class).
    pub is_new_place_for_body_generation: bool,
    pub is_rich_error: bool,
}

#[derive(Debug)]
pub struct CallableExtras {
    /// Container of top-level callables (`containerSource`); `None` for members (see the class).
    pub container: Option<Arc<ContainerSource>>,
    /// Annotations on the extension receiver parameter.
    pub receiver_annotations: Box<[AnnotationValue]>,
    pub return_value_status: ReturnValueStatus,
    /// `hasBackingFieldAttr` (JVM: the property signature has a field).
    pub has_backing_field: Option<bool>,
    /// `isDeserializedPropertyFromAnnotation`.
    pub is_from_annotation_class: bool,
    /// `FirPrimaryConstructor` vs secondary constructor.
    pub is_primary_constructor: bool,
}

static CLASS_EXTRAS: LazyLock<SideTable<ClassSymbol, ClassExtras>> = LazyLock::new(SideTable::new);
static CALLABLE_EXTRAS: LazyLock<SideTable<CallableSymbol, CallableExtras>> =
    LazyLock::new(SideTable::new);
/// `resolvedContractDescription` of deserialized functions and property accessors.
static CONTRACTS: LazyLock<SideTable<CallableSymbol, Arc<ResolvedContract>>> =
    LazyLock::new(SideTable::new);
static TYPE_PARAMETER_ANNOTATIONS: LazyLock<SideTable<TypeParamId, Box<[AnnotationValue]>>> =
    LazyLock::new(SideTable::new);

pub fn class_extras(symbol: ClassSymbol) -> Option<&'static ClassExtras> {
    CLASS_EXTRAS.get(&symbol)
}

pub fn callable_extras(symbol: CallableSymbol) -> Option<&'static CallableExtras> {
    CALLABLE_EXTRAS.get(&symbol)
}

/// The contract of a deserialized function or property accessor.
pub fn contract(symbol: CallableSymbol) -> Option<&'static Arc<ResolvedContract>> {
    CONTRACTS.get(&symbol)
}

pub(crate) fn set_contract(symbol: CallableSymbol, contract: ResolvedContract) {
    CONTRACTS.insert(symbol, Arc::new(contract));
}

/// Annotations of a deserialized type parameter (e.g. `@kotlin.internal.OnlyInputTypes`).
pub fn type_parameter_annotations(param: TypeParamId) -> &'static [AnnotationValue] {
    TYPE_PARAMETER_ANNOTATIONS
        .get(&param)
        .map_or(&[], |a| &a[..])
}

pub(crate) fn set_class_extras(symbol: ClassSymbol, extras: ClassExtras) {
    CLASS_EXTRAS.insert(symbol, extras);
}

pub(crate) fn set_callable_extras(symbol: CallableSymbol, extras: CallableExtras) {
    CALLABLE_EXTRAS.insert(symbol, extras);
}

pub(crate) fn set_type_parameter_annotations(
    param: TypeParamId,
    annotations: Box<[AnnotationValue]>,
) {
    if !annotations.is_empty() {
        TYPE_PARAMETER_ANNOTATIONS.insert(param, annotations);
    }
}
