// Package semantic is the rule-facing semantic model of one Kotlin file (port of the
// kestrel_semantic crate): resolved calls, expression types, declared symbols, smart casts and
// compiler diagnostics, addressed by CST node. The resolver implements Backend; rules use the
// Semantic view with its Type, Symbol and Call wrappers. Names follow the Analysis API.
package semantic

import (
	"slices"
	"sort"
	"strings"

	"github.com/agatan/kestrel/internal/syntax"
)

// TypeHandle is an opaque type handle, valid for the backend that produced it.
type TypeHandle uint32

// SymbolHandleKind tags a SymbolHandle.
type SymbolHandleKind uint8

const (
	HandleCallable SymbolHandleKind = iota + 1
	HandleClass
	HandleTypeParameter
)

// SymbolHandle is an opaque symbol handle (a declaration from source, a library or the JDK).
type SymbolHandle struct {
	Kind SymbolHandleKind
	ID   uint32
}

func CallableHandle(id uint32) SymbolHandle      { return SymbolHandle{HandleCallable, id} }
func ClassHandle(id uint32) SymbolHandle         { return SymbolHandle{HandleClass, id} }
func TypeParameterHandle(id uint32) SymbolHandle { return SymbolHandle{HandleTypeParameter, id} }

type SymbolKind uint8

const (
	KindClass SymbolKind = iota
	KindInterface
	KindObject
	KindEnumClass
	KindAnnotationClass
	KindAnonymousObject
	KindTypeAlias
	KindFunction
	KindConstructor
	KindProperty
	KindField // Java field or backing field.
	KindEnumEntry
	KindLocalVariable
	KindValueParameter
	KindAnonymousFunction // lambda or anonymous function
	KindPropertyAccessor
	KindJavaSyntheticProperty
	KindTypeParameter
)

func (k SymbolKind) IsClassLike() bool {
	switch k {
	case KindClass, KindInterface, KindObject, KindEnumClass, KindAnnotationClass, KindAnonymousObject, KindTypeAlias:
		return true
	}
	return false
}

// IsVariable: variables in the Analysis API sense (properties, locals, parameters, fields, enum entries).
func (k SymbolKind) IsVariable() bool {
	switch k {
	case KindProperty, KindField, KindEnumEntry, KindLocalVariable, KindValueParameter, KindJavaSyntheticProperty:
		return true
	}
	return false
}

var symbolKindNames = [...]string{"Class", "Interface", "Object", "EnumClass", "AnnotationClass", "AnonymousObject", "TypeAlias", "Function",
	"Constructor", "Property", "Field", "EnumEntry", "LocalVariable", "ValueParameter", "AnonymousFunction", "PropertyAccessor",
	"JavaSyntheticProperty", "TypeParameter"}

func (k SymbolKind) String() string { return symbolKindNames[k] }

// SymbolOrigin is where a declaration comes from (KaSymbolOrigin).
type SymbolOrigin uint8

const (
	OriginSource SymbolOrigin = iota
	OriginLibrary
	OriginJavaLibrary
	OriginJavaSource
	OriginBuiltIns
	OriginSynthetic
	OriginPlugin
)

var originNames = [...]string{"Source", "Library", "JavaLibrary", "JavaSource", "BuiltIns", "Synthetic", "Plugin"}

func (o SymbolOrigin) String() string { return originNames[o] }

type Visibility uint8

const (
	Public Visibility = iota
	Protected
	Internal
	Private
	PrivateToThis
	Local
	UnknownVisibility
)

var visibilityNames = [...]string{"Public", "Protected", "Internal", "Private", "PrivateToThis", "Local", "Unknown"}

func (v Visibility) String() string { return visibilityNames[v] }

type Modality uint8

const (
	Final Modality = iota
	Open
	Abstract
	Sealed
)

var modalityNames = [...]string{"Final", "Open", "Abstract", "Sealed"}

func (m Modality) String() string { return modalityNames[m] }

// Modifiers are the declaration modifiers after resolution.
type Modifiers struct {
	IsOverride, IsSuspend, IsInline, IsOperator, IsInfix, IsData, IsVar, IsConst, IsLateinit bool
	IsInner, IsCompanion, IsExternal, IsExpect, IsActual, IsValue, IsFunInterface, IsStatic  bool
	// IsVararg: a vararg value parameter.
	IsVararg bool
}

// SymbolInfo is the static description of a symbol.
type SymbolInfo struct {
	Kind SymbolKind
	// Name is the short name (`now`, `LocalDate`, `<init>`, `<anonymous>`).
	Name string
	// FqName with dots (`java.time.LocalDate.now`); local declarations have their short name.
	FqName string
	// ID in CallableId/ClassId form (`java/time/LocalDate.now`).
	ID string
	// ContainingClass is the FQ name of the class this is a member of ("" with HasContainingClass false: none).
	ContainingClass    string
	HasContainingClass bool
	Origin             SymbolOrigin
	Visibility         Visibility
	Modality           Modality
	Modifiers          Modifiers
	IsExtension        bool
	// HasStableParameterNames is KaFunctionSymbol.hasStableParameterNames (false for non-functions).
	HasStableParameterNames bool
	IsLocal                 bool
	// IsNonAbstractSealed: a sealed Java class that is not abstract (it has instances of its
	// own besides those of its permitted subclasses).
	IsNonAbstractSealed bool
}

type ParameterInfo struct {
	Name string
	// Ty is the declared type (for vararg parameters the array type).
	Ty TypeHandle
	// VarargElement is the element type of a vararg parameter.
	VarargElement    TypeHandle
	HasVarargElement bool
	HasDefaultValue  bool
	IsNoinline       bool
	IsCrossinline    bool
	Symbol           SymbolHandle
	HasSymbol        bool
}

// ConstantKind tags a ConstantValue.
type ConstantKind uint8

const (
	ConstBool ConstantKind = iota
	ConstChar
	ConstInt
	ConstUInt
	ConstFloat
	ConstString
	ConstNull
	ConstEnum
	ConstClass
	ConstAnnotation
	ConstArray
)

// ConstantValue is an annotation argument value.
type ConstantValue struct {
	Kind  ConstantKind
	Bool  bool
	Char  rune
	Int   int64
	UInt  uint64
	Float float64
	// Str: the string; for enums the FQ name of the enum class.
	Str string
	// Entry: the enum entry name.
	Entry      string
	Class      TypeHandle
	Annotation *AnnotationInfo
	Array      []ConstantValue
}

type AnnotationInfo struct {
	// FqName of the annotation class (`kotlin.Deprecated`).
	FqName    string
	Arguments []AnnotationArgument
}

type AnnotationArgument struct {
	Name  string
	Value ConstantValue
}

type Variance uint8

const (
	Invariant Variance = iota
	In
	Out
)

// TypeArgument is a star projection (Star) or a type with a variance.
type TypeArgument struct {
	Star     bool
	Variance Variance
	Type     TypeHandle
}

// Ty is the argument's type (false for a star projection).
func (a TypeArgument) Ty() (TypeHandle, bool) { return a.Type, !a.Star }

// TypeKindTag tags a TypeKind.
type TypeKindTag uint8

const (
	TypeClass TypeKindTag = iota
	TypeTypeParameter
	// TypeFlexible is a platform type lower..upper.
	TypeFlexible
	// TypeDefinitelyNotNull is `T & Any`.
	TypeDefinitelyNotNull
	TypeIntersection
	TypeError
	// TypeOther: captured types, type variables and other inference-internal types.
	TypeOther
)

// TypeKind is the shape of a type (type aliases expanded).
type TypeKind struct {
	Tag TypeKindTag
	// FqName (Class) or the parameter name (TypeParameter).
	FqName    string
	Arguments []TypeArgument
	Nullable  bool
	// Lower and Upper of a flexible type; Lower is the original of a definitely-not-null type.
	Lower, Upper TypeHandle
	Types        []TypeHandle
}

type CallKind uint8

const (
	// CallFunction: function or constructor call (also operators, invoke, delegated constructor calls).
	CallFunction CallKind = iota
	// CallVariableAccess: property / variable access.
	CallVariableAccess
	// CallCallableReference: `::foo`, `a::foo`.
	CallCallableReference
)

var callKindNames = [...]string{"Function", "VariableAccess", "CallableReference"}

func (k CallKind) String() string { return callKindNames[k] }

type ReceiverOwnerKind uint8

const (
	OwnerClass ReceiverOwnerKind = iota + 1
	OwnerExtensionReceiverOf
	OwnerContextParameterOf
)

// ReceiverOwner is the declaration an implicit or explicit `this` belongs to (Kind 0: none).
type ReceiverOwner struct {
	Kind   ReceiverOwnerKind
	Symbol SymbolHandle
}

// Declaration is the containingSymbol of the receiver parameter.
func (o ReceiverOwner) Declaration() SymbolHandle { return o.Symbol }

type CallArgument struct {
	// Node is the argument expression (for vararg parameters each element separately).
	Node syntax.NodeID
	// Parameter is the index into the callee's value parameters.
	Parameter uint32
	IsSpread  bool
}

// CallInfo is a successfully resolved call (KaCallableMemberCall).
type CallInfo struct {
	Kind   CallKind
	Symbol SymbolHandle
	// Node is the expression the information was found on.
	Node                                  syntax.NodeID
	DispatchReceiver, ExtensionReceiver   TypeHandle
	HasDispatchReceiver, HasExtensionRecv bool
	ExplicitReceiver                      syntax.NodeID
	HasExplicitReceiver                   bool
	Arguments                             []CallArgument
	TypeArguments                         []TypeHandle
	IsImplicitInvoke                      bool
	ReturnType                            TypeHandle
	HasReturnType                         bool
	// DispatchReceiverOwner and ExtensionReceiverOwner are the owners of the implicit `this`
	// passed as that receiver (Kind 0: the receiver is explicit or absent).
	DispatchReceiverOwner, ExtensionReceiverOwner ReceiverOwner
}

// ReceiverKind is how a call's dispatch or extension receiver is passed.
type ReceiverKind uint8

const (
	// ReceiverNone: the call has no such receiver.
	ReceiverNone ReceiverKind = iota
	// ReceiverExplicit: written at the call site (`a.f()`, `Orders.id`).
	ReceiverExplicit
	// ReceiverImplicitThis: the implicit `this` of a class, object or extension function.
	ReceiverImplicitThis
	// ReceiverImplicitLambda: the implicit `this` of a lambda with receiver.
	ReceiverImplicitLambda
)

var receiverKindNames = [...]string{"none", "explicit", "implicitThis", "implicitLambdaReceiver"}

func (k ReceiverKind) String() string { return receiverKindNames[k] }
func (k ReceiverKind) IsImplicit() bool {
	return k == ReceiverImplicitThis || k == ReceiverImplicitLambda
}

type SmartCastInfo struct {
	OriginalType, SmartCastType TypeHandle
	IsStable                    bool
}

// CompilerDiagnostic is a compiler diagnostic of the file.
type CompilerDiagnostic struct {
	Factory    string
	Node       syntax.NodeID
	Start, End uint32
	Args       []string
	Message    string
}

// Backend is implemented by the resolver for one analyzed file; all node ids refer to the
// file's syntax tree as given to the lint engine. Optional results return ok=false.
type Backend interface {
	ExplicitAPIModeActive() bool
	IsPackageReference(node syntax.NodeID) bool
	ExpressionType(node syntax.NodeID) (TypeHandle, bool)
	Call(node syntax.NodeID) (CallInfo, bool)
	ForLoopCalls(node syntax.NodeID) []CallInfo
	PropertyDelegateCalls(node syntax.NodeID) []CallInfo
	Reference(node syntax.NodeID) (SymbolHandle, bool)
	Declaration(node syntax.NodeID) (SymbolHandle, bool)
	SmartCast(node syntax.NodeID) (SmartCastInfo, bool)
	ThisOwner(node syntax.NodeID) (ReceiverOwner, bool)
	IsExhaustiveWhen(node syntax.NodeID) bool
	TypeReference(node syntax.NodeID) (TypeHandle, bool)
	// Diagnostics are sorted by node.
	Diagnostics() []CompilerDiagnostic
	TypeKind(ty TypeHandle) TypeKind
	TypeAbbreviation(ty TypeHandle) (TypeHandle, bool)
	RenderType(ty TypeHandle) string
	IsSubtype(sub, sup TypeHandle) bool
	IsSubclassOf(ty TypeHandle, fqName string) bool
	CanBeNull(ty TypeHandle) bool
	WithNullability(ty TypeHandle, nullable bool) TypeHandle
	TypeClass(ty TypeHandle) (SymbolHandle, bool)
	ClassType(fqName string) (TypeHandle, bool)
	TopLevelCallables(pkg, name string) []SymbolHandle
	SymbolInfo(s SymbolHandle) SymbolInfo
	SymbolKind(s SymbolHandle) SymbolKind
	SymbolFqName(s SymbolHandle) string
	SymbolVisibility(s SymbolHandle) Visibility
	PropertyAccessor(s SymbolHandle, setter bool) (SymbolHandle, bool)
	ValueParameters(s SymbolHandle) []ParameterInfo
	ReturnType(s SymbolHandle) (TypeHandle, bool)
	ReceiverType(s SymbolHandle) (TypeHandle, bool)
	TypeParameters(s SymbolHandle) []SymbolHandle
	Annotations(s SymbolHandle) []AnnotationInfo
	Overridden(s SymbolHandle) []SymbolHandle
	Supertypes(class SymbolHandle) []TypeHandle
	DeclarationNode(s SymbolHandle) (syntax.NodeID, bool)
	// InspectDeclaration calls visitor with the declaration's tree, node and semantic view
	// (possibly of another source file); false when the source is not available.
	InspectDeclaration(s SymbolHandle, visitor func(t *syntax.Tree, node syntax.NodeID, sem Semantic)) bool
	DeclaredMembers(class SymbolHandle) []SymbolHandle
	MemberScopeCallables(class SymbolHandle) []SymbolHandle
	// EnumEntries of an enum class in declaration order.
	EnumEntries(class SymbolHandle) []SymbolHandle
	// SealedInheritors are the direct subclasses of a sealed class or interface (source classes:
	// those of the analyzed module).
	SealedInheritors(class SymbolHandle) []SymbolHandle
}

// Semantic is the rule-facing view of a Backend.
type Semantic struct{ B Backend }

func (s Semantic) Ty(h TypeHandle) Type         { return Type{s, h} }
func (s Semantic) Symbol(h SymbolHandle) Symbol { return Symbol{s, h} }

func (s Semantic) ExplicitAPIModeActive() bool                { return s.B.ExplicitAPIModeActive() }
func (s Semantic) IsPackageReference(node syntax.NodeID) bool { return s.B.IsPackageReference(node) }

// ExpressionType is `expr.expressionType`.
func (s Semantic) ExpressionType(node syntax.NodeID) (Type, bool) {
	h, ok := s.B.ExpressionType(node)
	return Type{s, h}, ok
}

// Call is `expr.resolveToCall()?.singleCallOrNull()`.
func (s Semantic) Call(node syntax.NodeID) (Call, bool) {
	c, ok := s.B.Call(node)
	return Call{s, c}, ok
}

func (s Semantic) calls(infos []CallInfo) []Call {
	out := make([]Call, len(infos))
	for i, c := range infos {
		out[i] = Call{s, c}
	}
	return out
}

func (s Semantic) ForLoopCalls(node syntax.NodeID) []Call { return s.calls(s.B.ForLoopCalls(node)) }
func (s Semantic) PropertyDelegateCalls(node syntax.NodeID) []Call {
	return s.calls(s.B.PropertyDelegateCalls(node))
}

// Reference is `ref.mainReference.resolveToSymbol()`.
func (s Semantic) Reference(node syntax.NodeID) (Symbol, bool) {
	h, ok := s.B.Reference(node)
	return Symbol{s, h}, ok
}

// Declaration is `declaration.symbol`.
func (s Semantic) Declaration(node syntax.NodeID) (Symbol, bool) {
	h, ok := s.B.Declaration(node)
	return Symbol{s, h}, ok
}

func (s Semantic) SmartCast(node syntax.NodeID) (SmartCastInfo, bool) { return s.B.SmartCast(node) }
func (s Semantic) ThisOwner(node syntax.NodeID) (ReceiverOwner, bool) { return s.B.ThisOwner(node) }
func (s Semantic) IsExhaustiveWhen(node syntax.NodeID) bool           { return s.B.IsExhaustiveWhen(node) }

func (s Semantic) TypeReference(node syntax.NodeID) (Type, bool) {
	h, ok := s.B.TypeReference(node)
	return Type{s, h}, ok
}

// DiagnosticsOn are the compiler diagnostics reported directly on node (directDiagnostics).
func (s Semantic) DiagnosticsOn(node syntax.NodeID) []CompilerDiagnostic {
	all := s.B.Diagnostics()
	start := sort.Search(len(all), func(i int) bool { return all[i].Node >= node })
	end := start
	for end < len(all) && all[end].Node == node {
		end++
	}
	return all[start:end]
}

func (s Semantic) Diagnostics() []CompilerDiagnostic { return s.B.Diagnostics() }

// TopLevelCallables is `findTopLevelCallables(packageName, name)`.
func (s Semantic) TopLevelCallables(pkg, name string) []Symbol {
	return s.symbols(s.B.TopLevelCallables(pkg, name))
}

// ClassType is `buildClassType(ClassId(...))` with star projections.
func (s Semantic) ClassType(fqName string) (Type, bool) {
	h, ok := s.B.ClassType(fqName)
	return Type{s, h}, ok
}

func (s Semantic) symbols(hs []SymbolHandle) []Symbol {
	out := make([]Symbol, len(hs))
	for i, h := range hs {
		out[i] = Symbol{s, h}
	}
	return out
}

// Type is a KaType.
type Type struct {
	S Semantic
	H TypeHandle
}

func (t Type) Abbreviation() (Type, bool) {
	h, ok := t.S.B.TypeAbbreviation(t.H)
	return Type{t.S, h}, ok
}

func (t Type) Kind() TypeKind { return t.S.B.TypeKind(t.H) }

// FqName of the classifier, looking through platform types (lower bound) and `T & Any`; false
// for type parameters, intersections and errors.
func (t Type) FqName() (string, bool) {
	k := t.Kind()
	switch k.Tag {
	case TypeClass:
		return k.FqName, true
	case TypeFlexible, TypeDefinitelyNotNull:
		return t.S.Ty(k.Lower).FqName()
	}
	return "", false
}

// IsClass: the classifier is exactly fqName (any nullability and arguments).
func (t Type) IsClass(fqName string) bool {
	n, ok := t.FqName()
	return ok && n == fqName
}

// IsMarkedNullable is ConeKotlinType.isMarkedNullable.
func (t Type) IsMarkedNullable() bool {
	k := t.Kind()
	switch k.Tag {
	case TypeClass, TypeTypeParameter:
		return k.Nullable
	case TypeFlexible:
		return t.S.Ty(k.Lower).IsMarkedNullable() && t.S.Ty(k.Upper).IsMarkedNullable()
	}
	return false
}

func (t Type) CanBeNull() bool  { return t.S.B.CanBeNull(t.H) }
func (t Type) IsFlexible() bool { return t.Kind().Tag == TypeFlexible }
func (t Type) IsError() bool    { return t.Kind().Tag == TypeError }

func (t Type) Arguments() []TypeArgument {
	k := t.Kind()
	switch k.Tag {
	case TypeClass:
		return k.Arguments
	case TypeFlexible, TypeDefinitelyNotNull:
		return t.S.Ty(k.Lower).Arguments()
	}
	return nil
}

// Argument is the type of the i-th argument (false for star projections or missing arguments).
func (t Type) Argument(i int) (Type, bool) {
	args := t.Arguments()
	if i >= len(args) || args[i].Star {
		return Type{}, false
	}
	return Type{t.S, args[i].Type}, true
}

// IsSubtypeOf is `type.isSubtypeOf(classId)` (type arguments and nullability ignored).
func (t Type) IsSubtypeOf(fqName string) bool { return t.S.B.IsSubclassOf(t.H, fqName) }

// IsSubtypeOfType is full subtyping.
func (t Type) IsSubtypeOfType(other Type) bool { return t.S.B.IsSubtype(t.H, other.H) }

func (t Type) WithNullability(nullable bool) Type {
	return Type{t.S, t.S.B.WithNullability(t.H, nullable)}
}

func (t Type) LowerBound() Type {
	if k := t.Kind(); k.Tag == TypeFlexible {
		return Type{t.S, k.Lower}
	}
	return t
}

func (t Type) UpperBound() Type {
	if k := t.Kind(); k.Tag == TypeFlexible {
		return Type{t.S, k.Upper}
	}
	return t
}

func (t Type) ClassSymbol() (Symbol, bool) {
	h, ok := t.S.B.TypeClass(t.H)
	return Symbol{t.S, h}, ok
}

// Render is the fully qualified rendering (`kotlin.collections.List<kotlin.String>?`).
func (t Type) Render() string { return t.S.B.RenderType(t.H) }

func (t Type) IsUnit() bool    { return t.IsClass("kotlin.Unit") && !t.IsMarkedNullable() }
func (t Type) IsNothing() bool { return t.IsClass("kotlin.Nothing") }
func (t Type) IsBoolean() bool { return t.IsClass("kotlin.Boolean") }
func (t Type) IsString() bool  { return t.IsClass("kotlin.String") }
func (t Type) IsAny() bool     { return t.IsClass("kotlin.Any") }

// IsPrimitive: kotlin.{Boolean,Char,Byte,Short,Int,Long,Float,Double}, not nullable.
func (t Type) IsPrimitive() bool {
	if t.CanBeNull() {
		return false
	}
	n, ok := t.FqName()
	if !ok {
		return false
	}
	switch n {
	case "kotlin.Boolean", "kotlin.Char", "kotlin.Byte", "kotlin.Short", "kotlin.Int", "kotlin.Long", "kotlin.Float", "kotlin.Double":
		return true
	}
	return false
}

func digitsSuffix(n, prefix string) bool {
	d, ok := strings.CutPrefix(n, prefix)
	if !ok || d == "" {
		return false
	}
	for i := 0; i < len(d); i++ {
		if d[i] < '0' || d[i] > '9' {
			return false
		}
	}
	return true
}

// IsFunctionType: kotlin.FunctionN, kotlin.coroutines.SuspendFunctionN, kotlin.reflect.K(Suspend)FunctionN.
func (t Type) IsFunctionType() bool {
	n, ok := t.FqName()
	if !ok {
		return false
	}
	for _, p := range []string{"kotlin.Function", "kotlin.coroutines.SuspendFunction", "kotlin.reflect.KFunction", "kotlin.reflect.KSuspendFunction"} {
		if digitsSuffix(n, p) {
			return true
		}
	}
	return false
}

func (t Type) IsSuspendFunctionType() bool {
	n, ok := t.FqName()
	return ok && digitsSuffix(n, "kotlin.coroutines.SuspendFunction")
}

// Symbol is a KaSymbol.
type Symbol struct {
	S Semantic
	H SymbolHandle
}

func (s Symbol) PropertyAccessor(setter bool) (Symbol, bool) {
	h, ok := s.S.B.PropertyAccessor(s.H, setter)
	return Symbol{s.S, h}, ok
}

func (s Symbol) Info() SymbolInfo                 { return s.S.B.SymbolInfo(s.H) }
func (s Symbol) Kind() SymbolKind                 { return s.S.B.SymbolKind(s.H) }
func (s Symbol) FqName() string                   { return s.S.B.SymbolFqName(s.H) }
func (s Symbol) Visibility() Visibility           { return s.S.B.SymbolVisibility(s.H) }
func (s Symbol) ValueParameters() []ParameterInfo { return s.S.B.ValueParameters(s.H) }

func (s Symbol) ReturnType() (Type, bool) {
	h, ok := s.S.B.ReturnType(s.H)
	return Type{s.S, h}, ok
}

func (s Symbol) ReceiverType() (Type, bool) {
	h, ok := s.S.B.ReceiverType(s.H)
	return Type{s.S, h}, ok
}

func (s Symbol) TypeParameters() []Symbol      { return s.S.symbols(s.S.B.TypeParameters(s.H)) }
func (s Symbol) Annotations() []AnnotationInfo { return s.S.B.Annotations(s.H) }

func (s Symbol) HasAnnotation(fqName string) bool {
	for _, a := range s.Annotations() {
		if a.FqName == fqName {
			return true
		}
	}
	return false
}

// Overridden are the directly overridden declarations.
func (s Symbol) Overridden() []Symbol { return s.S.symbols(s.S.B.Overridden(s.H)) }

// AllOverridden are all overridden declarations (transitively), each once, never s itself.
func (s Symbol) AllOverridden() []Symbol {
	var out []Symbol
	seen := map[SymbolHandle]bool{s.H: true}
	stack := s.Overridden()
	for len(stack) > 0 {
		x := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if seen[x.H] {
			continue
		}
		seen[x.H] = true
		stack = append(stack, x.Overridden()...)
		out = append(out, x)
	}
	return out
}

func (s Symbol) Supertypes() []Type {
	hs := s.S.B.Supertypes(s.H)
	out := make([]Type, len(hs))
	for i, h := range hs {
		out[i] = Type{s.S, h}
	}
	return out
}

// IsSubtypeOf: the class-like symbol is fqName or extends/implements it, directly or
// transitively (Type.IsSubtypeOf of its type); false for other symbols.
func (s Symbol) IsSubtypeOf(fqName string) bool {
	if !s.Kind().IsClassLike() {
		return false
	}
	if s.FqName() == fqName {
		return true
	}
	return slices.ContainsFunc(s.Supertypes(), func(t Type) bool { return t.IsSubtypeOf(fqName) })
}

func (s Symbol) DeclarationNode() (syntax.NodeID, bool) { return s.S.B.DeclarationNode(s.H) }

// InspectDeclaration gives the declaration's source tree, node and semantic view (also of
// another source file) to visitor.
func (s Symbol) InspectDeclaration(visitor func(t *syntax.Tree, node syntax.NodeID, sem Semantic)) bool {
	return s.S.B.InspectDeclaration(s.H, visitor)
}

func (s Symbol) DeclaredMembers() []Symbol { return s.S.symbols(s.S.B.DeclaredMembers(s.H)) }

// MemberScopeCallables are the member functions and properties including inherited ones.
func (s Symbol) MemberScopeCallables() []Symbol { return s.S.symbols(s.S.B.MemberScopeCallables(s.H)) }

// EnumEntries of an enum class in declaration order (none for other symbols).
func (s Symbol) EnumEntries() []Symbol { return s.S.symbols(s.S.B.EnumEntries(s.H)) }

// SealedInheritors are the direct subclasses of a sealed class or interface (none for other
// symbols); for source classes those of the analyzed module.
func (s Symbol) SealedInheritors() []Symbol { return s.S.symbols(s.S.B.SealedInheritors(s.H)) }

// Call is a resolved call (KaCallableMemberCall).
type Call struct {
	S    Semantic
	Info CallInfo
}

func (c Call) Kind() CallKind { return c.Info.Kind }
func (c Call) Symbol() Symbol { return Symbol{c.S, c.Info.Symbol} }
func (c Call) FqName() string { return c.Symbol().Info().FqName }

func (c Call) DispatchReceiver() (Type, bool) {
	return Type{c.S, c.Info.DispatchReceiver}, c.Info.HasDispatchReceiver
}

func (c Call) ExtensionReceiver() (Type, bool) {
	return Type{c.S, c.Info.ExtensionReceiver}, c.Info.HasExtensionRecv
}

func (c Call) Arguments() []CallArgument { return c.Info.Arguments }

// ArgumentsOf are the argument expressions mapped to parameter index.
func (c Call) ArgumentsOf(index uint32) []syntax.NodeID {
	var out []syntax.NodeID
	for _, a := range c.Info.Arguments {
		if a.Parameter == index {
			out = append(out, a.Node)
		}
	}
	return out
}

func (c Call) ReturnType() (Type, bool) { return Type{c.S, c.Info.ReturnType}, c.Info.HasReturnType }

// ImplicitReceiver is the owner of the implicit receiver used by the call: the dispatch
// receiver's, else the extension receiver's (Kind 0: none).
func (c Call) ImplicitReceiver() ReceiverOwner {
	if c.Info.DispatchReceiverOwner.Kind != 0 {
		return c.Info.DispatchReceiverOwner
	}
	return c.Info.ExtensionReceiverOwner
}

func (c Call) DispatchReceiverKind() ReceiverKind {
	return c.receiverKind(c.Info.HasDispatchReceiver, c.Info.DispatchReceiverOwner)
}

func (c Call) ExtensionReceiverKind() ReceiverKind {
	return c.receiverKind(c.Info.HasExtensionRecv, c.Info.ExtensionReceiverOwner)
}

func (c Call) receiverKind(has bool, owner ReceiverOwner) ReceiverKind {
	switch {
	case !has:
		return ReceiverNone
	case owner.Kind == 0:
		return ReceiverExplicit
	// Lambdas with receiver and anonymous functions with receiver (`fun Foo.() {}`) alike.
	case owner.Kind == OwnerExtensionReceiverOf && c.S.Symbol(owner.Symbol).Kind() == KindAnonymousFunction:
		return ReceiverImplicitLambda
	}
	return ReceiverImplicitThis
}

func (c Call) TypeArguments() []Type {
	out := make([]Type, len(c.Info.TypeArguments))
	for i, h := range c.Info.TypeArguments {
		out[i] = Type{c.S, h}
	}
	return out
}
