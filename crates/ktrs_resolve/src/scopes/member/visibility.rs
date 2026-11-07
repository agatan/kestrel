//! Port of core/compiler.common/src/org/jetbrains/kotlin/descriptors/Visibilities.kt (`compare`,
//! `isPrivate`), core/compiler.common.jvm/src/org/jetbrains/kotlin/descriptors/java/
//! JavaVisibilities.kt (`compareTo`, `normalize`) and `FirVisibilityChecker.isVisibleForOverriding`
//! (compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/FirVisibilityChecker.kt) from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::Visibility;
use ktrs_sema::name::FqName;
use ktrs_sema::symbols::CallableSymbol;

use super::{original_or_self, status, ModuleKey, ScopeEnv};

/// `Visibilities.isPrivate`.
#[inline]
pub fn is_private(v: Visibility) -> bool {
    matches!(v, Visibility::Private | Visibility::PrivateToThis)
}

/// `Visibilities.compareLocal`.
fn compare_local(first: Visibility, second: Visibility) -> Option<i32> {
    if first == second {
        return Some(0);
    }
    let index = |v: Visibility| match v {
        Visibility::PrivateToThis | Visibility::Private => Some(0),
        Visibility::Internal | Visibility::Protected => Some(1),
        Visibility::Public => Some(2),
        _ => None,
    };
    match (index(first), index(second)) {
        (Some(a), Some(b)) if a != b => Some(a - b),
        _ => None,
    }
}

/// `Visibility.compareTo` (with the Java overrides).
fn compare_to(this: Visibility, other: Visibility) -> Option<i32> {
    match this {
        Visibility::PackagePrivate => {
            if this == other {
                Some(0)
            } else if is_private(other) {
                Some(1)
            } else {
                Some(-1)
            }
        }
        Visibility::ProtectedAndPackage => {
            if this == other {
                Some(0)
            } else if other == Visibility::Internal {
                None
            } else if is_private(other) {
                Some(1)
            } else {
                Some(-1)
            }
        }
        _ => compare_local(this, other),
    }
}

/// `Visibilities.compare`.
pub fn compare(first: Visibility, second: Visibility) -> Option<i32> {
    if let Some(r) = compare_to(first, second) {
        return Some(r);
    }
    compare_to(second, first).map(|r| -r)
}

/// `Visibility.normalize()`.
pub fn normalize(v: Visibility) -> Visibility {
    match v {
        Visibility::PackagePrivate | Visibility::ProtectedAndPackage => Visibility::Protected,
        v => v,
    }
}

/// `FirVisibilityChecker.isVisibleForOverriding(derivedClassModuleData, packageOfDerivedClass,
/// candidateInBaseClass)`.
pub fn is_visible_for_overriding(env: &dyn ScopeEnv, derived_module: ModuleKey, derived_package: FqName, candidate_in_base_class: CallableSymbol) -> bool {
    // It is important for package-private visibility as fake override can be in another package.
    let candidate = original_or_self(candidate_in_base_class);
    match status(candidate).visibility {
        Visibility::Internal => {
            let module = ModuleKey::of(candidate.data().origin);
            module == derived_module || env.is_friend_module(module)
        }
        Visibility::Private | Visibility::PrivateToThis => false,
        Visibility::Protected => true,
        // `JvmVisibilityChecker.platformOverrideVisibilityCheck`.
        Visibility::PackagePrivate => candidate.data().id.package == derived_package,
        _ => true,
    }
}
