//! Port of compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/model/PostponedResolvedAtomMarker.kt
//! and the postponed-atom part of
//! compiler/resolution.common/src/org/jetbrains/kotlin/resolve/calls/inference/components/ConstraintSystemUtilContext.kt
//! (implemented by compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/inference/ConeConstraintSystemUtilContext.kt)
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Body resolution implements these traits for its FIR-like atoms (`ConeResolvedLambdaAtom`,
//! `ConeLambdaWithTypeVariableAsExpectedTypeAtom`, `ConeResolvedCallableReferenceAtom`,
//! collection literals, context-sensitive names). Atoms are shared objects upstream and are
//! mutated through any reference (`reviseExpectedType`, ...), so the mutating methods take
//! `&self` (implementations use interior mutability). `is` checks of upstream become the
//! `as_*` accessors and `cone_kind`.

use ktrs_sema::types::{TypeId, TypeVarId};

use crate::inference::model::position::ConstraintPosition;

/// The sealed `ConePostponedResolvedAtom` hierarchy (fir .../resolve/calls/candidate/PostponedAtoms.kt).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConePostponedAtomKind {
    /// `ConeResolvedLambdaAtom` (a `ConeLambdaAtom`, function-like, not revisable).
    ResolvedLambda,
    /// `ConeLambdaWithTypeVariableAsExpectedTypeAtom` (a `ConeLambdaAtom`, revisable).
    LambdaWithTypeVariableAsExpectedType,
    /// `ConeResolvedCallableReferenceAtom` (revisable).
    ResolvedCallableReference,
    /// `ConeCollectionLiteralAtom` (expected type as static receiver).
    CollectionLiteral,
    /// `ConeSimpleNameForContextSensitiveResolution` (expected type as static receiver).
    SimpleNameForContextSensitiveResolution,
    /// `ConeContextSensitiveAlternativeForQualifierAtom` (IDE mode only).
    ContextSensitiveAlternativeForQualifier,
}

impl ConePostponedAtomKind {
    /// `this is ConeLambdaAtom`.
    pub fn is_lambda_atom(self) -> bool {
        matches!(self, ConePostponedAtomKind::ResolvedLambda | ConePostponedAtomKind::LambdaWithTypeVariableAsExpectedType)
    }
}

/// `PostponedResolvedAtomMarker`.
pub trait PostponedResolvedAtomMarker {
    fn expected_type(&self) -> Option<TypeId>;
    fn analyzed(&self) -> bool;

    /// Which FIR atom this is.
    fn cone_kind(&self) -> ConePostponedAtomKind;

    /// `this as? FunctionLikeAtomMarker`.
    fn as_function_like(&self) -> Option<&dyn FunctionLikeAtomMarker> {
        None
    }

    /// `this as? PostponedAtomWithRevisableExpectedType`.
    fn as_revisable(&self) -> Option<&dyn PostponedAtomWithRevisableExpectedType> {
        None
    }

    /// `this is ExpectedTypeAsStaticReceiverAtomMarker`.
    fn is_expected_type_as_static_receiver(&self) -> bool {
        matches!(self.cone_kind(), ConePostponedAtomKind::CollectionLiteral | ConePostponedAtomKind::SimpleNameForContextSensitiveResolution)
    }
}

/// `FunctionLikeAtomMarker`: a lambda or a callable reference.
pub trait FunctionLikeAtomMarker: PostponedResolvedAtomMarker {
    /// Types that need to be proper to start the analysis of the atom (unless PCLA):
    /// receiver/value parameter types, or an expected type variable.
    fn input_types(&self) -> Vec<TypeId>;

    /// The type that might be refined after the analysis (usually the return type).
    fn output_type(&self) -> Option<TypeId>;
}

/// What a revisable atom is (`is LambdaWithTypeVariableAsExpectedTypeMarker` /
/// `is PostponedCallableReferenceMarker`).
pub enum RevisableAtomKind<'r> {
    Lambda(&'r dyn LambdaWithTypeVariableAsExpectedTypeMarker),
    /// `PostponedCallableReferenceMarker` with `needsResolution`.
    CallableReference { needs_resolution: bool },
}

/// `PostponedAtomWithRevisableExpectedType` (FIR's are all
/// `PostponedAtomWithRevisableExpectedTypeAndRegisteredTypeVariables`), plus the atom part of
/// `ConstraintSystemUtilContext`.
pub trait PostponedAtomWithRevisableExpectedType: FunctionLikeAtomMarker {
    fn revised_expected_type(&self) -> Option<TypeId>;
    fn revise_expected_type(&self, expected_type: TypeId);

    /// `registeredTypeVariables`.
    fn registered_type_variables(&self) -> Vec<TypeVarId>;
    /// `addRegisteredTypeVariables(typeVariables)`.
    fn add_registered_type_variables(&self, type_variables: &[TypeVarId]);

    fn revisable_kind(&self) -> RevisableAtomKind<'_>;

    /// `createArgumentConstraintPosition(argument)`: `ConeRegularLambdaArgumentConstraintPosition`
    /// for a return expression of an anonymous function, `ConeArgumentConstraintPosition` otherwise.
    fn create_argument_constraint_position(&self) -> ConstraintPosition;
    /// `isFunctionExpression()`: an anonymous function that is not a lambda.
    fn is_function_expression(&self) -> bool;
    /// `isFunctionExpressionWithReceiver()`.
    fn is_function_expression_with_receiver(&self) -> bool;
    /// `contextParameterCountOfFunctionExpression()`.
    fn context_parameter_count_of_function_expression(&self) -> usize;
    /// `isLambda()`.
    fn is_lambda(&self) -> bool;
    /// `isSuspend()`.
    fn is_suspend(&self) -> bool;
}

/// `LambdaWithTypeVariableAsExpectedTypeMarker`.
pub trait LambdaWithTypeVariableAsExpectedTypeMarker: PostponedAtomWithRevisableExpectedType {
    fn parameter_types_from_declaration(&self) -> Option<Vec<Option<TypeId>>>;
    fn update_parameter_types_from_declaration(&self, types: Option<Vec<Option<TypeId>>>);

    /// `extractLambdaParameterTypesFromDeclaration(declaration)`: for a lambda, the declared
    /// value parameter types (`None` when there are no parameters); for a function expression,
    /// context parameter, receiver and value parameter types.
    fn extract_lambda_parameter_types_from_declaration(&self) -> Option<Vec<Option<TypeId>>>;
}

/// Reference identity of atoms (`anotherArgument == argument`).
#[inline]
pub fn same_atom<A: ?Sized, B: ?Sized>(a: &A, b: &B) -> bool {
    std::ptr::addr_eq(a as *const A, b as *const B)
}
