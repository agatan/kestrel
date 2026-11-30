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

// ExpressionCheckers are the lists by FIR expression class (those reachable without
// resolved bodies: annotation calls of the file arena).
type ExpressionCheckers struct {
	Basic, Call, AnnotationCall []ExpressionChecker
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
		Class:    []DeclarationChecker{openMemberChecker},
		Property: []DeclarationChecker{inapplicableLateinitChecker},
		Function: []DeclarationChecker{tailrecFunctionChecker},
	},
}

// PortedFactories are the factories the ported checkers report (the oracle compares them).
var PortedFactories = []string{
	"INAPPLICABLE_LATEINIT_MODIFIER",
	"NON_FINAL_MEMBER_IN_FINAL_CLASS",
	"NON_FINAL_MEMBER_IN_OBJECT",
	"TAILREC_ON_VIRTUAL_MEMBER_ERROR",
}
