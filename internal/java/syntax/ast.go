package syntax

// Port of crates/kestrel_java/src/syntax/ast.rs: the declaration-level Java syntax tree. Method
// bodies, initializer blocks and the bodies of enum constants are skipped; expressions are
// kept only as far as constant evaluation and annotation values need them (EOther stands for
// everything else).

import "github.com/agatan/kestrel/internal/sema"

// Span is a byte range of the source text.
type Span struct{ Start, End uint32 }

// PrimType is a primitive type keyword (numbered like java.PrimitiveType; PVoid is void).
type PrimType uint8

const (
	PVoid PrimType = iota
	PBoolean
	PChar
	PByte
	PShort
	PInt
	PFloat
	PLong
	PDouble
)

type Ident struct {
	Name sema.Name
	Span Span
}

type CompilationUnit struct {
	Package *PackageDecl
	Imports []ImportDecl
	Types   []*TypeDecl
	// Module is the module declaration of a module-info.java.
	Module *ModuleDecl
	Errors []ParseError
}

// ModuleDecl is a module declaration (JLS 7.7): its name, requires and exports directives
// (opens, uses and provides are not modeled).
type ModuleDecl struct {
	// Name is dotted (kotlin.stdlib).
	Name     string
	IsOpen   bool
	Requires []ModuleRequires
	Exports  []ModuleExports
}

type ModuleRequires struct {
	Module                 string
	IsTransitive, IsStatic bool
}

// ModuleExports is `exports p;` (To empty) or `exports p to m1, m2;`.
type ModuleExports struct {
	// Package is dotted.
	Package string
	To      []string
}

type ParseError struct {
	Offset  uint32
	Message string
}

type PackageDecl struct {
	Annotations []AnnotationAst
	Name        []Ident
}

type ImportKind uint8

const (
	ImportType ImportKind = iota
	ImportStatic
	ImportModule
)

type ImportDecl struct {
	Kind ImportKind
	// Name is without the trailing `.*`; for module imports, the module name.
	Name     []Ident
	OnDemand bool
}

// Modifier flags.
const (
	ModPublic uint32 = 1 << iota
	ModProtected
	ModPrivate
	ModStatic
	ModFinal
	ModAbstract
	ModNative
	ModSynchronized
	ModTransient
	ModVolatile
	ModStrictfp
	ModDefault
	ModSealed
	ModNonSealed
	ModValue
)

type Modifiers struct {
	Flags       uint32
	Annotations []AnnotationAst
	// DeprecatedDoc: preceded by a Javadoc comment with @deprecated.
	DeprecatedDoc bool
}

func (m *Modifiers) Has(flag uint32) bool { return m.Flags&flag != 0 }

type TypeDeclKind uint8

const (
	DeclClass TypeDeclKind = iota
	DeclInterface
	DeclEnum
	DeclRecord
	DeclAnnotation
)

type TypeDecl struct {
	Kind           TypeDeclKind
	Modifiers      Modifiers
	Name           Ident
	TypeParameters []TypeParameterAst
	Extends        []TypeAst
	Implements     []TypeAst
	// Permits is meaningful when HasPermits (a permits clause).
	Permits          []TypeAst
	HasPermits       bool
	RecordComponents []ParameterAst
	Members          []Member
	Span             Span
}

func (t *TypeDecl) IsInterface() bool { return t.Kind == DeclInterface || t.Kind == DeclAnnotation }

// NestedType is the member type named name (nil: none).
func (t *TypeDecl) NestedType(name sema.Name) *TypeDecl {
	for i := range t.Members {
		if m := t.Members[i].Type; m != nil && m.Name.Name == name {
			return m
		}
	}
	return nil
}

// Member is exactly one of a field, method, enum constant or nested type.
type Member struct {
	Field        *FieldDecl
	Method       *MethodDecl
	EnumConstant *EnumConstantDecl
	Type         *TypeDecl
}

type FieldDecl struct {
	Modifiers Modifiers
	// Type is the declarator's type (declarator dimensions applied).
	Type        TypeAst
	Name        Ident
	Initializer *Expr
	Span        Span
}

type EnumConstantDecl struct {
	Modifiers Modifiers
	Name      Ident
	Span      Span
}

type MethodDecl struct {
	Modifiers      Modifiers
	TypeParameters []TypeParameterAst
	// ReturnType is nil for constructors (including compact canonical constructors).
	ReturnType *TypeAst
	Name       Ident
	Parameters []ParameterAst
	// IsCompactConstructor: a compact canonical record constructor (no parameter list).
	IsCompactConstructor bool
	// DefaultValue of an annotation interface element.
	DefaultValue *Expr
	HasBody      bool
	Span         Span
}

type ParameterAst struct {
	Modifiers Modifiers
	// Type: for varargs, the array type (the `...` is its outermost level).
	Type      TypeAst
	IsVarargs bool
	Name      Ident
	Span      Span
}

type TypeParameterAst struct {
	Annotations []AnnotationAst
	Name        Ident
	Bounds      []TypeAst
}

type TypeAstKind uint8

const (
	TyPrimitive TypeAstKind = iota
	TyClass
	TyArray
	// TyWildcard only as a type argument.
	TyWildcard
)

// TypeAst: TyPrimitive Prim, Annotations, Span; TyClass Parts, Span; TyArray Component and
// Annotations (written before this level's `[` or `...`); TyWildcard Annotations, Bound (nil:
// none), IsExtends, Span.
type TypeAst struct {
	Kind        TypeAstKind
	Prim        PrimType
	IsExtends   bool
	Annotations []AnnotationAst
	// Parts are the dot-separated parts as written (java.util.Map.Entry has four);
	// annotations and type arguments are attached to the part they follow/precede.
	Parts     []TypePart
	Component *TypeAst
	Bound     *TypeAst
	Span      Span
}

type TypePart struct {
	Annotations []AnnotationAst
	Name        Ident
	// TypeArguments with HasTypeArguments (`<...>`); empty with it for a diamond.
	TypeArguments    []TypeAst
	HasTypeArguments bool
}

type AnnotationAst struct {
	Name      []Ident
	Arguments []AnnotationArgumentAst
	Span      Span
}

type AnnotationArgumentAst struct {
	// Name is nil for the single-element shorthand @A(v).
	Name  *Ident
	Value Expr
}

type LiteralKind uint8

const (
	LitInt LiteralKind = iota
	LitLong
	LitFloat
	LitDouble
	LitChar
	LitString
	LitTextBlock
	LitTrue
	LitFalse
	LitNull
)

type UnaryOp uint8

const (
	UPlus UnaryOp = iota
	UMinus
	UBitNot
	UNot
)

type BinaryOp uint8

const (
	BMul BinaryOp = iota
	BDiv
	BRem
	BAdd
	BSub
	BShl
	BShr
	BUShr
	BLt
	BGt
	BLe
	BGe
	BEq
	BNe
	BBitAnd
	BBitXor
	BBitOr
	BAnd
	BOr
)

type ExprKind uint8

const (
	ELiteral ExprKind = iota
	// EName: `a`, `a.b.c` (an expression name or a qualified constant reference).
	EName
	EUnary
	// EBinary: a left-associative chain of operators of equal precedence.
	EBinary
	EConditional
	ECast
	EParen
	// EClassLiteral: `T.class` (also `int.class`, `void.class`, `T[].class`).
	EClassLiteral
	// EArrayInit: `{a, b}` in annotation values and array initializers.
	EArrayInit
	EAnnotation
	// EOther: any other expression (calls, new, lambdas, ...): never a constant.
	EOther
)

type BinaryRest struct {
	Op   BinaryOp
	Expr Expr
}

// Expr: ELiteral Lit, Span; EName Names; EUnary UnOp, Operand; EBinary Operand (the first
// operand), Rest; EConditional Cond, Then, Else; ECast Type, Operand; EParen Operand;
// EClassLiteral Type; EArrayInit Elements; EAnnotation Annotation.
type Expr struct {
	Kind       ExprKind
	Lit        LiteralKind
	UnOp       UnaryOp
	Span       Span
	Names      []Ident
	Operand    *Expr
	Rest       []BinaryRest
	Cond       *Expr
	Then       *Expr
	Else       *Expr
	Type       *TypeAst
	Elements   []Expr
	Annotation *AnnotationAst
}
