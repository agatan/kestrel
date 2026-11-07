//! `ResolutionMode` (port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/
//! ResolutionMode.kt from the Kotlin project, Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0. Modified: translated to Rust).
//!
//! Identical to `calls::ResolutionMode`; body resolution uses this copy until the calls module
//! is wired into the crate, after which it becomes a re-export.

use ktrs_sema::hir::Source;
use ktrs_sema::types::TypeId;

/// `ResolutionMode`.
#[derive(Clone, Debug, PartialEq)]
pub enum ResolutionMode {
    /// `ContextDependent` (with `hintForContextSensitiveResolution`).
    ContextDependent { hint_for_context_sensitive_resolution: Option<TypeId> },
    /// `Delegate`.
    Delegate,
    /// `ContextIndependent`.
    ContextIndependent,
    /// `ReceiverResolution` / `ReceiverResolution.ForCallableReference`.
    ReceiverResolution { for_callable_reference: bool },
    /// `WithExpectedType`.
    WithExpected(WithExpectedType),
    /// `WithStatus`.
    WithStatus,
    /// `UpdateImplicitTypeRef`.
    UpdateImplicitTypeRef(TypeId),
    /// `AssignmentLValue`.
    AssignmentLValue,
}

/// `ResolutionMode.WithExpectedType`.
#[derive(Clone, Debug, PartialEq)]
pub struct WithExpectedType {
    pub expected_type: TypeId,
    /// Source of `expectedTypeRef` (for diagnostics on the expected type).
    pub expected_type_source: Source,
    pub last_statement_in_block: bool,
    pub from_cast: bool,
    /// `arrayLiteralPosition != null` (annotation arguments/parameters).
    pub array_literal_position: Option<ArrayLiteralPosition>,
    pub hint_for_context_sensitive_resolution: Option<TypeId>,
    pub force_full_completion: bool,
}

/// `ResolutionMode.ArrayLiteralPosition`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrayLiteralPosition {
    AnnotationArgument,
    AnnotationParameter,
}

impl ResolutionMode {
    pub const CONTEXT_DEPENDENT: ResolutionMode = ResolutionMode::ContextDependent { hint_for_context_sensitive_resolution: None };
    pub const RECEIVER_RESOLUTION: ResolutionMode = ResolutionMode::ReceiverResolution { for_callable_reference: false };

    /// `WithExpectedType(expectedTypeRef)` with defaults.
    pub fn with_expected_type(expected_type: TypeId) -> ResolutionMode {
        ResolutionMode::WithExpected(WithExpectedType {
            expected_type,
            expected_type_source: Source::NONE,
            last_statement_in_block: false,
            from_cast: false,
            array_literal_position: None,
            hint_for_context_sensitive_resolution: None,
            force_full_completion: true,
        })
    }

    /// `forceFullCompletion`.
    pub fn force_full_completion(&self) -> bool {
        match self {
            ResolutionMode::ContextDependent { .. } | ResolutionMode::Delegate | ResolutionMode::WithStatus | ResolutionMode::UpdateImplicitTypeRef(_) => false,
            ResolutionMode::ContextIndependent | ResolutionMode::ReceiverResolution { .. } | ResolutionMode::AssignmentLValue => true,
            ResolutionMode::WithExpected(w) => w.force_full_completion,
        }
    }

    /// `ResolutionMode.expectedType` (null for casts).
    pub fn expected_type(&self) -> Option<TypeId> {
        match self {
            ResolutionMode::WithExpected(w) if !w.from_cast => Some(w.expected_type),
            _ => None,
        }
    }

    /// `hintForContextSensitiveResolution`.
    pub fn hint_for_context_sensitive_resolution(&self) -> Option<TypeId> {
        match self {
            ResolutionMode::ContextDependent { hint_for_context_sensitive_resolution } => *hint_for_context_sensitive_resolution,
            ResolutionMode::WithExpected(w) => w.hint_for_context_sensitive_resolution,
            _ => None,
        }
    }

    /// `this is ResolutionMode.ContextDependent`.
    pub fn is_context_dependent(&self) -> bool {
        matches!(self, ResolutionMode::ContextDependent { .. })
    }
}

