//! What the model builders need to know about classes other than the one being built.
//!
//! Implemented by [`crate::JavaModelSession`]; split out as a trait so the two producers stay
//! independent of how classes are found (sources, classpath, Kotlin sources via
//! [`crate::ExternalClassProvider`]).

use std::sync::Arc;

use ktrs_sema::name::{ClassId, FqName, Name};

use crate::error::Result;
use crate::model::{JavaClassifierType, JavaConstant, JavaVisibility};

/// The resolution-free part of a class header: everything type construction needs about a
/// referenced class (raw-ness, implicit outer type arguments, member-type visibility), and
/// nothing that requires resolving names, so it can be computed without recursion.
#[derive(Clone, Debug, PartialEq)]
pub struct ClassShape {
    pub type_parameters: Vec<Name>,
    pub is_static: bool,
    pub is_interface: bool,
    pub visibility: JavaVisibility,
}

pub(crate) trait Env: Sync {
    /// Existence probe (`classesByQName(classId) != null` / java-direct `tryResolve`). Never
    /// triggers resolution of the class.
    fn class_exists(&self, id: ClassId) -> Result<bool>;

    fn class_shape(&self, id: ClassId) -> Result<Option<Arc<ClassShape>>>;

    /// For the `$`-heuristic of `ClassifierResolutionContext.resolveByInternalName`: whether `id`
    /// is a binary class whose own `InnerClasses` view maps `internal_name` to `id`.
    fn binary_class_maps_internal_name(&self, id: ClassId, internal_name: &str) -> Result<bool>;

    /// Resolved direct supertypes (cycle-guarded; `None` when unknown or in a cycle).
    fn supertypes(&self, id: ClassId) -> Result<Option<Arc<[JavaClassifierType]>>>;

    /// Annotation class declares `@Target(TYPE_USE)` (Java) / `@Target(TYPE)` (Kotlin).
    fn is_type_use_annotation(&self, id: ClassId) -> Result<bool>;

    /// Constant value of field `name` declared in class `id` (Java constant variable or Kotlin
    /// `const val`), cycle-guarded.
    fn constant_value(&self, id: ClassId, name: Name) -> Result<Option<JavaConstant>>;

    /// Whether class `id` declares a field `name` (for constant-name lookup through supertypes).
    fn declares_field(&self, id: ClassId, name: Name) -> Result<bool>;

    /// Packages a `import module M;` brings into scope (JLS 7.5.5).
    fn module_packages(&self, module: &str) -> Vec<FqName>;
}

/// `Name.isValidIdentifier`.
pub fn is_valid_identifier(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('<')
        && !name.chars().any(|c| matches!(c, '.' | '/' | '\\'))
}
