//! `JvmDeclarationCheckers`, `JvmExpressionCheckers`, `JvmTypeCheckers`.
//!
//! Port of the checker sets of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/
//! analysis/jvm/checkers/{JvmDeclarationCheckers,JvmExpressionCheckers,JvmTypeCheckers}.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; only ported checkers are
//! listed.

use super::registry::Checkers;

pub fn jvm_checkers() -> Checkers {
    Checkers::default()
}
