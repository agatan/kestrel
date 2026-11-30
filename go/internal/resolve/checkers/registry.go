package checkers

// Port of the checker registries (DeclarationCheckers, CommonDeclarationCheckers,
// JvmDeclarationCheckers, ...) via crates/ktrs_resolve/src/checkers/registry.rs: a checker is a
// function, a registry a struct of checker lists by element kind.

type (
	DeclarationChecker func(*Context, *DeclNode, *Reporter)
	ExpressionChecker  func(*Context, *ExprNode, *Reporter)
	TypeChecker        func(*Context, *TypeRefNode, *Reporter)
	FileChecker        func(*Context, *Reporter)
)

// DeclarationCheckers are the lists by FIR declaration class; a declaration runs the lists of
// all classes it is an instance of.
type DeclarationCheckers struct {
	Basic, ClassLike, Class, RegularClass, AnonymousObject, TypeAlias []DeclarationChecker
	Callable, Function, SimpleFunction, Constructor, Property         []DeclarationChecker
	PropertyAccessor, BackingField, ValueParameter, TypeParameter     []DeclarationChecker
	EnumEntry, AnonymousFunction, AnonymousInitializer                []DeclarationChecker
	File                                                              []FileChecker
}

// ExpressionCheckers are the lists by FIR expression class.
type ExpressionCheckers struct {
	Basic, QualifiedAccessExpression, Call, FunctionCall, PropertyAccessExpression      []ExpressionChecker
	IntegerLiteralOperatorCall, VariableAssignment, TryExpression, WhenExpression       []ExpressionChecker
	LoopExpression, LoopJump, BooleanOperatorExpression, ReturnExpression, Block        []ExpressionChecker
	AnnotationCall, CheckNotNullCall, ElvisExpression, GetClassCall, SafeCallExpression []ExpressionChecker
	SmartCastExpression, TypeOperatorCall, ResolvedQualifier, EqualityOperatorCall      []ExpressionChecker
	StringConcatenationCall, ThrowExpression, CallableReferenceAccess                   []ExpressionChecker
	ThisReceiverExpression, LiteralExpression, AnonymousFunctionAsExpression            []ExpressionChecker
	DelegatedConstructorCall, ComponentCall, CollectionLiteral, InaccessibleReceiver    []ExpressionChecker
}

// TypeCheckers are typeRefCheckers.
type TypeCheckers struct {
	TypeRef []TypeChecker
}

// Checkers are all checkers of a platform.
type Checkers struct {
	Declarations DeclarationCheckers
	Expressions  ExpressionCheckers
	Types        TypeCheckers
}

// JVM are the checkers of a JVM compilation (common + JVM), in upstream registration order
// restricted to the ported ones.
var JVM = &Checkers{
	Declarations: DeclarationCheckers{
		Basic:             []DeclarationChecker{missingDependencySupertypeInDeclarationsChecker},
		Class:             []DeclarationChecker{memberPropertiesChecker, openMemberChecker},
		File:              []FileChecker{topLevelPropertiesChecker},
		Property:          []DeclarationChecker{initializerTypeMismatchChecker, inapplicableLateinitChecker},
		Function:          []DeclarationChecker{tailrecFunctionChecker},
		AnonymousFunction: []DeclarationChecker{missingDependencyClassForLambdaReceiverChecker},
		ValueParameter:    []DeclarationChecker{missingDependencyClassForLambdaParameterChecker, valueParameterDefaultValueTypeMismatchChecker},
		Callable:          []DeclarationChecker{implicitReturnTypeAnnotationMissingDependencyChecker},
	},
	Expressions: ExpressionCheckers{
		QualifiedAccessExpression: []ExpressionChecker{missingDependencySupertypeInQualifiedAccessChecker, missingDependencyClassChecker},
		TryExpression:             []ExpressionChecker{catchParameterChecker},
		WhenExpression:            []ExpressionChecker{exhaustiveWhenChecker},
		ThrowExpression:           []ExpressionChecker{throwExpressionTypeChecker},
		ReturnExpression:          []ExpressionChecker{functionReturnTypeMismatchChecker},
		VariableAssignment:        []ExpressionChecker{reassignmentAndInvisibleSetterChecker, assignmentTypeMismatchChecker},
	},
	Types: TypeCheckers{
		TypeRef: []TypeChecker{missingDependencyClassInTypeAliasTypeChecker},
	},
}

// PortedFactories are the factories the ported checkers report (the oracle compares them).
var PortedFactories = []string{
	"ABSTRACT_DELEGATED_PROPERTY",
	"ABSTRACT_PROPERTY_IN_NON_ABSTRACT_CLASS",
	"ABSTRACT_PROPERTY_WITHOUT_TYPE",
	"ABSTRACT_PROPERTY_WITH_INITIALIZER",
	"ASSIGNMENT_TYPE_MISMATCH",
	"BACKING_FIELD_IN_INTERFACE",
	"CATCH_PARAMETER_WITH_DEFAULT_VALUE",
	"DELEGATED_PROPERTY_IN_INTERFACE",
	"ELSE_MISPLACED_IN_WHEN",
	"EXPECTED_DELEGATED_PROPERTY",
	"EXPECTED_LATEINIT_PROPERTY",
	"EXPECTED_PROPERTY_INITIALIZER",
	"EXPLICIT_FIELD_MUST_BE_INITIALIZED",
	"EXTENSION_PROPERTY_MUST_HAVE_ACCESSORS_OR_BE_ABSTRACT",
	"EXTENSION_PROPERTY_WITH_BACKING_FIELD",
	"FIELD_INITIALIZER_TYPE_MISMATCH",
	"INAPPLICABLE_LATEINIT_MODIFIER",
	"INC_DEC_SHOULD_NOT_RETURN_UNIT",
	"INITIALIZER_TYPE_MISMATCH",
	"INVALID_IF_AS_EXPRESSION",
	"INVISIBLE_SETTER",
	"LATEINIT_PROPERTY_WITHOUT_TYPE",
	"MISSING_DEPENDENCY_CLASS",
	"MISSING_DEPENDENCY_CLASS_IN_EXPRESSION_TYPE",
	"MISSING_DEPENDENCY_CLASS_IN_LAMBDA_PARAMETER",
	"MISSING_DEPENDENCY_CLASS_IN_LAMBDA_RECEIVER",
	"MISSING_DEPENDENCY_CLASS_IN_TYPEALIAS",
	"MISSING_DEPENDENCY_IN_INFERRED_TYPE_ANNOTATION_ERROR",
	"MISSING_DEPENDENCY_IN_INFERRED_TYPE_ANNOTATION_WARNING",
	"MISSING_DEPENDENCY_SUPERCLASS",
	"MISSING_DEPENDENCY_SUPERCLASS_WARNING",
	"MUST_BE_INITIALIZED",
	"MUST_BE_INITIALIZED_OR_BE_ABSTRACT",
	"MUST_BE_INITIALIZED_OR_BE_ABSTRACT_WARNING",
	"MUST_BE_INITIALIZED_OR_BE_FINAL",
	"MUST_BE_INITIALIZED_OR_BE_FINAL_WARNING",
	"MUST_BE_INITIALIZED_OR_FINAL_OR_ABSTRACT",
	"MUST_BE_INITIALIZED_OR_FINAL_OR_ABSTRACT_WARNING",
	"MUST_BE_INITIALIZED_WARNING",
	"NON_FINAL_MEMBER_IN_FINAL_CLASS",
	"NON_FINAL_MEMBER_IN_OBJECT",
	"NO_ELSE_IN_WHEN",
	"NULL_FOR_NONNULL_TYPE",
	"PRIVATE_PROPERTY_IN_INTERFACE",
	"PROPERTY_INITIALIZER_IN_INTERFACE",
	"PROPERTY_INITIALIZER_NO_BACKING_FIELD",
	"PROPERTY_WITH_NO_TYPE_NO_INITIALIZER",
	"REDUNDANT_ELSE_IN_WHEN",
	"RESULT_TYPE_MISMATCH",
	"RETURN_TYPE_MISMATCH",
	"SETTER_PROJECTED_OUT",
	"SMARTCAST_IMPOSSIBLE",
	"TAILREC_ON_VIRTUAL_MEMBER_ERROR",
	"THROWABLE_TYPE_MISMATCH",
	"TYPE_PARAMETER_IN_CATCH_CLAUSE",
	"UNNECESSARY_LATEINIT",
	"VAL_OR_VAR_ON_CATCH_PARAMETER",
	"VAL_REASSIGNMENT",
	"VAL_REASSIGNMENT_VIA_BACKING_FIELD_ERROR",
	"VARIABLE_EXPECTED",
}
