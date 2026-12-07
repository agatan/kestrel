package checkers

// Port of the checker registries (DeclarationCheckers, CommonDeclarationCheckers,
// JvmDeclarationCheckers, ...) via crates/kestrel_resolve/src/checkers/registry.rs: a checker is a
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
