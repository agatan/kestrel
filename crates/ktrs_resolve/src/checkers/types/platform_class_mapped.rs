//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! type/PlatformClassMappedToKotlinTypeRefChecker.kt and `FirJavaClassMapper.
//! getCorrespondingKotlinClass` (compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/resolve/
//! FirJavaClassMapper.kt) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust.

use crate::checkers::context::{CheckerContext, Reporter, TypeRefNode};
use crate::checkers::renderers;
use crate::java::class_map::java_to_kotlin_class_map;

/// `PlatformClassMappedToKotlinTypeRefChecker` (with the JVM class mapper).
pub fn platform_class_mapped_to_kotlin_type_ref_checker(_ctx: &CheckerContext<'_>, t: &TypeRefNode<'_>, reporter: &mut Reporter<'_>) {
    let Some(ty) = t.ty else { return };
    let Some(class) = ty.lower_bound_if_flexible().class_id() else { return };
    if let Some(kotlin) = java_to_kotlin_class_map().map_java_to_kotlin(class.as_fq_name()) {
        reporter.report(t.type_ref.source, "PLATFORM_CLASS_MAPPED_TO_KOTLIN", vec![renderers::class_id(kotlin)]);
    }
}
