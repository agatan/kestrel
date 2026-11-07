//! `JvmDeclarationCheckers`, `JvmExpressionCheckers`, `JvmTypeCheckers`.
//!
//! Port of the checker sets of compiler/fir/checkers/checkers.jvm/src/org/jetbrains/kotlin/fir/
//! analysis/jvm/checkers/{JvmDeclarationCheckers,JvmExpressionCheckers,JvmTypeCheckers}.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust; only ported checkers are
//! listed.

use super::expression::java_nullability as jn;
use super::registry::{Checkers, DeclarationCheckers, ExpressionCheckers};

pub fn jvm_checkers() -> Checkers {
    Checkers {
        declarations: DeclarationCheckers { property: vec![jn::property_java_nullability_warning_checker], ..Default::default() },
        expressions: ExpressionCheckers {
            function_call: vec![jn::qualified_access_java_nullability_warning_checker],
            throw_expression: vec![jn::throw_java_nullability_warning_checker],
            variable_assignment: vec![jn::assignment_java_nullability_warning_checker],
            boolean_operator_expression: vec![jn::condition_java_nullability_warning_checker],
            loop_expression: vec![jn::condition_java_nullability_warning_checker],
            when_expression: vec![jn::condition_java_nullability_warning_checker],
            return_expression: vec![jn::return_java_nullability_warning_checker],
            ..Default::default()
        },
        ..Default::default()
    }
}
