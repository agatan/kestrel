//! Checker registries: the checker lists per FIR element kind and their platform composition.
//!
//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! {declaration/DeclarationCheckers,expression/ExpressionCheckers,type/TypeCheckers,
//! CommonDeclarationCheckers,CommonExpressionCheckers,CommonTypeCheckers}.kt and
//! checkers.jvm/.../Jvm{Declaration,Expression,Type}Checkers.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust; a checker is a function, a registry a struct of
//! checker lists by element kind (`ComposedDeclarationCheckers` is [`Checkers::compose`]).

use super::context::{CheckerContext, DeclNode, ExprNode, Reporter, TypeRefNode};

pub type DeclarationChecker = fn(&CheckerContext<'_>, &DeclNode<'_>, &mut Reporter<'_>);
pub type ExpressionChecker = fn(&CheckerContext<'_>, &ExprNode<'_>, &mut Reporter<'_>);
pub type TypeChecker = fn(&CheckerContext<'_>, &TypeRefNode<'_>, &mut Reporter<'_>);
pub type FileChecker = fn(&CheckerContext<'_>, &mut Reporter<'_>);

/// `DeclarationCheckers`: lists by FIR declaration class. A declaration runs the lists of all
/// classes it is an instance of (e.g. a named function runs `basic`, `callable`, `function` and
/// `simple_function`).
#[derive(Default, Clone)]
pub struct DeclarationCheckers {
    /// `basicDeclarationCheckers` (every declaration).
    pub basic: Vec<DeclarationChecker>,
    /// `fileCheckers`.
    pub file: Vec<FileChecker>,
    /// `classLikeCheckers` (classes, objects, anonymous objects, type aliases).
    pub class_like: Vec<DeclarationChecker>,
    /// `classCheckers` (regular classes and anonymous objects).
    pub class: Vec<DeclarationChecker>,
    /// `regularClassCheckers`.
    pub regular_class: Vec<DeclarationChecker>,
    /// `anonymousObjectCheckers`.
    pub anonymous_object: Vec<DeclarationChecker>,
    /// `typeAliasCheckers`.
    pub type_alias: Vec<DeclarationChecker>,
    /// `callableDeclarationCheckers`.
    pub callable: Vec<DeclarationChecker>,
    /// `functionCheckers` (named and anonymous functions, constructors, accessors).
    pub function: Vec<DeclarationChecker>,
    /// `simpleFunctionCheckers` (`FirNamedFunction`).
    pub simple_function: Vec<DeclarationChecker>,
    /// `constructorCheckers`.
    pub constructor: Vec<DeclarationChecker>,
    /// `propertyCheckers`.
    pub property: Vec<DeclarationChecker>,
    /// `propertyAccessorCheckers`.
    pub property_accessor: Vec<DeclarationChecker>,
    /// `backingFieldCheckers`.
    pub backing_field: Vec<DeclarationChecker>,
    /// `valueParameterCheckers`.
    pub value_parameter: Vec<DeclarationChecker>,
    /// `typeParameterCheckers`.
    pub type_parameter: Vec<DeclarationChecker>,
    /// `enumEntryCheckers`.
    pub enum_entry: Vec<DeclarationChecker>,
    /// `anonymousFunctionCheckers`.
    pub anonymous_function: Vec<DeclarationChecker>,
    /// `anonymousInitializerCheckers`.
    pub anonymous_initializer: Vec<DeclarationChecker>,
}

/// `ExpressionCheckers`: lists by FIR expression class.
#[derive(Default, Clone)]
pub struct ExpressionCheckers {
    /// `basicExpressionCheckers` (every statement).
    pub basic: Vec<ExpressionChecker>,
    /// `qualifiedAccessExpressionCheckers` (property accesses, calls, callable references,
    /// component calls, `this`).
    pub qualified_access_expression: Vec<ExpressionChecker>,
    /// `callCheckers` (`FirCall`: function, delegated constructor, annotation, component,
    /// string concatenation, type operator, equality, `!!` calls).
    pub call: Vec<ExpressionChecker>,
    /// `functionCallCheckers` (`FirFunctionCall`, incl. component and implicit invoke calls).
    pub function_call: Vec<ExpressionChecker>,
    /// `propertyAccessExpressionCheckers`.
    pub property_access_expression: Vec<ExpressionChecker>,
    /// `integerLiteralOperatorCallCheckers`.
    pub integer_literal_operator_call: Vec<ExpressionChecker>,
    /// `variableAssignmentCheckers`.
    pub variable_assignment: Vec<ExpressionChecker>,
    /// `tryExpressionCheckers`.
    pub try_expression: Vec<ExpressionChecker>,
    /// `whenExpressionCheckers`.
    pub when_expression: Vec<ExpressionChecker>,
    /// `loopExpressionCheckers`.
    pub loop_expression: Vec<ExpressionChecker>,
    /// `loopJumpCheckers`.
    pub loop_jump: Vec<ExpressionChecker>,
    /// `booleanOperatorExpressionCheckers`.
    pub boolean_operator_expression: Vec<ExpressionChecker>,
    /// `returnExpressionCheckers`.
    pub return_expression: Vec<ExpressionChecker>,
    /// `blockCheckers`.
    pub block: Vec<ExpressionChecker>,
    /// `annotationCallCheckers`.
    pub annotation_call: Vec<ExpressionChecker>,
    /// `checkNotNullCallCheckers`.
    pub check_not_null_call: Vec<ExpressionChecker>,
    /// `elvisExpressionCheckers`.
    pub elvis_expression: Vec<ExpressionChecker>,
    /// `getClassCallCheckers`.
    pub get_class_call: Vec<ExpressionChecker>,
    /// `safeCallExpressionCheckers`.
    pub safe_call_expression: Vec<ExpressionChecker>,
    /// `smartCastExpressionCheckers`.
    pub smart_cast_expression: Vec<ExpressionChecker>,
    /// `typeOperatorCallCheckers`.
    pub type_operator_call: Vec<ExpressionChecker>,
    /// `resolvedQualifierCheckers`.
    pub resolved_qualifier: Vec<ExpressionChecker>,
    /// `equalityOperatorCallCheckers`.
    pub equality_operator_call: Vec<ExpressionChecker>,
    /// `stringConcatenationCallCheckers`.
    pub string_concatenation_call: Vec<ExpressionChecker>,
    /// `throwExpressionCheckers`.
    pub throw_expression: Vec<ExpressionChecker>,
    /// `callableReferenceAccessCheckers`.
    pub callable_reference_access: Vec<ExpressionChecker>,
    /// `thisReceiverExpressionCheckers`.
    pub this_receiver_expression: Vec<ExpressionChecker>,
    /// `whileLoopCheckers` / `doWhileLoopCheckers` are part of `loop_expression`.
    /// `literalExpressionCheckers`.
    pub literal_expression: Vec<ExpressionChecker>,
    /// `anonymousFunctionAsExpressionCheckers`.
    pub anonymous_function_as_expression: Vec<ExpressionChecker>,
    /// `delegatedConstructorCallCheckers`.
    pub delegated_constructor_call: Vec<ExpressionChecker>,
    /// `componentCallCheckers`.
    pub component_call: Vec<ExpressionChecker>,
    /// `collectionLiteralCheckers`.
    pub collection_literal: Vec<ExpressionChecker>,
    /// `inaccessibleReceiverCheckers`.
    pub inaccessible_receiver: Vec<ExpressionChecker>,
}

/// `TypeCheckers`.
#[derive(Default, Clone)]
pub struct TypeCheckers {
    /// `typeRefCheckers` (resolved type refs).
    pub type_ref: Vec<TypeChecker>,
}

/// All checkers of a platform.
#[derive(Default, Clone)]
pub struct Checkers {
    pub declarations: DeclarationCheckers,
    pub expressions: ExpressionCheckers,
    pub types: TypeCheckers,
}

macro_rules! compose_fields {
    ($dst:expr, $src:expr, $($f:ident),*) => {$( $dst.$f.extend($src.$f.iter().copied()); )*};
}

impl Checkers {
    /// `ComposedDeclarationCheckers` etc.: the common checkers followed by the platform ones.
    pub fn compose(mut self, other: &Checkers) -> Checkers {
        compose_fields!(
            self.declarations,
            other.declarations,
            basic,
            file,
            class_like,
            class,
            regular_class,
            anonymous_object,
            type_alias,
            callable,
            function,
            simple_function,
            constructor,
            property,
            property_accessor,
            backing_field,
            value_parameter,
            type_parameter,
            enum_entry,
            anonymous_function,
            anonymous_initializer
        );
        compose_fields!(
            self.expressions,
            other.expressions,
            basic,
            qualified_access_expression,
            call,
            function_call,
            property_access_expression,
            integer_literal_operator_call,
            variable_assignment,
            try_expression,
            when_expression,
            loop_expression,
            loop_jump,
            boolean_operator_expression,
            return_expression,
            block,
            annotation_call,
            check_not_null_call,
            elvis_expression,
            get_class_call,
            safe_call_expression,
            smart_cast_expression,
            type_operator_call,
            resolved_qualifier,
            equality_operator_call,
            string_concatenation_call,
            throw_expression,
            callable_reference_access,
            this_receiver_expression,
            literal_expression,
            anonymous_function_as_expression,
            delegated_constructor_call,
            component_call,
            collection_literal,
            inaccessible_receiver
        );
        compose_fields!(self.types, other.types, type_ref);
        self
    }

    /// The checkers of a JVM compilation (`CommonDeclarationCheckers` + `JvmDeclarationCheckers`,
    /// ...).
    pub fn jvm() -> &'static Checkers {
        static JVM: std::sync::LazyLock<Checkers> = std::sync::LazyLock::new(|| super::common::common_checkers().compose(&super::jvm::jvm_checkers()));
        &JVM
    }
}
