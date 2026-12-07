package dfa

// Port of statements.kt, model.kt and DfaType.kt via crates/kestrel_resolve/src/dfa/statements.rs.

import (
	"fmt"
	"strings"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// DfaTypeKind tags a DfaType.
type DfaTypeKind uint8

const (
	DfaCone DfaTypeKind = iota
	DfaSymbolType
	DfaBooleanLiteral
)

// DfaType is DfaType.
type DfaType struct {
	Kind   DfaTypeKind
	Cone   sema.TypeId
	Symbol DfaSymbol
	Bool   bool
}

func (t DfaType) String() string {
	switch t.Kind {
	case DfaCone:
		return sema.RenderType(t.Cone)
	case DfaSymbolType:
		return t.Symbol.String()
	}
	return fmt.Sprint(t.Bool)
}

// String renders a symbol as the Rust Debug of DfaSymbol does.
func (s DfaSymbol) String() string {
	switch s.Kind {
	case SymClass:
		return fmt.Sprintf("Class(ClassSymbol(%d))", s.Class)
	case SymExtensionReceiver:
		return fmt.Sprintf("ExtensionReceiver(CallableSymbol(%d))", s.Callable)
	}
	return fmt.Sprintf("Callable(CallableSymbol(%d))", s.Callable)
}

// Operation is Operation.
type Operation uint8

const (
	EqTrue Operation = iota
	EqFalse
	EqNull
	NotEqNull
	IsNullableNonError
)

// valueIfKnown is valueIfKnown(given) (false: unknown).
func (o Operation) valueIfKnown(given Operation) (bool, bool) {
	switch o {
	case EqTrue, EqFalse:
		if given == NotEqNull || given == IsNullableNonError {
			return false, false
		}
		return given == o, true
	case EqNull:
		if given == IsNullableNonError {
			return false, false
		}
		return given == EqNull, true
	case NotEqNull:
		if given == IsNullableNonError {
			return false, false
		}
		return given != EqNull, true
	}
	if given == NotEqNull {
		return false, false
	}
	return true, true
}

func (o Operation) String() string {
	return [...]string{"== True", "== False", "== Null", "!= Null", "is NonError?"}[o]
}

// OperationStatement is OperationStatement.
type OperationStatement struct {
	Variable  DataFlowVariable
	Operation Operation
}

func (s OperationStatement) Equal(o OperationStatement) bool {
	return s.Operation == o.Operation && s.Variable.Equal(o.Variable)
}

func (s OperationStatement) String() string { return s.Variable.String() + " " + s.Operation.String() }

type (
	typeVec    = PVec[sema.TypeId, byValue[sema.TypeId]]
	dfaTypeVec = PVec[DfaType, byValue[DfaType]]
)

// TypeStatement is TypeStatement (PersistentTypeStatement and MutableTypeStatement).
type TypeStatement struct {
	Variable DataFlowVariable
	Upper    typeVec
	Lower    dfaTypeVec
}

func NewTypeStatement(v DataFlowVariable) TypeStatement { return TypeStatement{Variable: v} }

func (s TypeStatement) IsEmpty() bool { return s.Upper.Len() == 0 && s.Lower.Len() == 0 }

func (s TypeStatement) Equal(o TypeStatement) bool {
	return s.Variable.Equal(o.Variable) && s.Upper.Equal(o.Upper) && s.Lower.Equal(o.Lower)
}

// WithVariable is copy(variable = ...).
func (s TypeStatement) WithVariable(v DataFlowVariable) TypeStatement {
	s.Variable = v
	return s
}

// AddAll is this += other (MutableTypeStatement.plusAssign).
func (s *TypeStatement) AddAll(o TypeStatement) {
	s.Upper = s.Upper.SetAddingAll(o.Upper.Items())
	s.Lower = s.Lower.SetAddingAll(o.Lower.Items())
}

// RenderType is renderType().
func (s TypeStatement) RenderType() string {
	var parts []string
	if s.Upper.Len() != 0 {
		us := make([]string, s.Upper.Len())
		for i, t := range s.Upper.Items() {
			us[i] = sema.RenderType(t)
		}
		parts = append(parts, strings.Join(us, " & "))
	}
	if s.Lower.Len() != 0 {
		ls := make([]string, s.Lower.Len())
		for i, t := range s.Lower.Items() {
			ls[i] = t.String()
		}
		parts = append(parts, "¬("+strings.Join(ls, " | ")+")")
	}
	return strings.Join(parts, " & ")
}

func (s TypeStatement) String() string { return s.Variable.String() + ": " + s.RenderType() }

// SmartCastedType is TypeStatement.smartCastedType(context).
func (s TypeStatement) SmartCastedType(x ts.Context, original sema.TypeId) sema.TypeId {
	if s.Upper.Len() == 0 {
		return original
	}
	types := append(append(make([]sema.TypeId, 0, s.Upper.Len()+1), s.Upper.Items()...), original)
	return x.IntersectTypes(types)
}

// Statement is Statement: an operation statement or a type statement (IsType).
type Statement struct {
	IsType    bool
	Operation OperationStatement
	Type      TypeStatement
}

func (s Statement) Variable() DataFlowVariable {
	if s.IsType {
		return s.Type.Variable
	}
	return s.Operation.Variable
}

func (s Statement) Equal(o Statement) bool {
	if s.IsType != o.IsType {
		return false
	}
	if s.IsType {
		return s.Type.Equal(o.Type)
	}
	return s.Operation.Equal(o.Operation)
}

// replaceVariable is Statement.replaceVariable(from, to).
func (s Statement) replaceVariable(from, to *RealVariable) Statement {
	if !s.Variable().Real.Equal(from) || s.Variable().Real == nil {
		return s
	}
	v := RealDFV(to)
	if s.IsType {
		s.Type = s.Type.WithVariable(v)
	} else {
		s.Operation.Variable = v
	}
	return s
}

func (s Statement) String() string {
	if s.IsType {
		return s.Type.String()
	}
	return s.Operation.String()
}

// Implication is Implication.
type Implication struct {
	Condition OperationStatement
	Effect    Statement
}

func (i Implication) Equal(o Implication) bool {
	return i.Condition.Equal(o.Condition) && i.Effect.Equal(o.Effect)
}

func (i Implication) String() string { return i.Condition.String() + " -> " + i.Effect.String() }

type (
	implicationVec = PVec[Implication, byEqual[Implication]]
	realVarVec     = PVec[*RealVariable, byEqual[*RealVariable]]
)

// TypeStatements is TypeStatements (Map<DataFlowVariable, TypeStatement>, insertion ordered).
type TypeStatements struct {
	keys []DataFlowVariable
	vals []TypeStatement
}

func (m *TypeStatements) Len() int { return len(m.keys) }

func (m *TypeStatements) find(k DataFlowVariable) int {
	for i, x := range m.keys {
		if x.Equal(k) {
			return i
		}
	}
	return -1
}

func (m *TypeStatements) Get(k DataFlowVariable) (TypeStatement, bool) {
	if i := m.find(k); i >= 0 {
		return m.vals[i], true
	}
	return TypeStatement{}, false
}

// Put inserts or replaces (keeping the position).
func (m *TypeStatements) Put(k DataFlowVariable, v TypeStatement) {
	if i := m.find(k); i >= 0 {
		m.vals[i] = v
		return
	}
	m.keys, m.vals = append(m.keys, k), append(m.vals, v)
}

// entry is the statement of k, created empty at the end when absent.
func (m *TypeStatements) entry(k DataFlowVariable) *TypeStatement {
	i := m.find(k)
	if i < 0 {
		m.keys, m.vals = append(m.keys, k), append(m.vals, NewTypeStatement(k))
		i = len(m.keys) - 1
	}
	return &m.vals[i]
}

func (m *TypeStatements) Keys() []DataFlowVariable { return m.keys }
func (m *TypeStatements) Values() []TypeStatement  { return m.vals }

func (m *TypeStatements) clone() TypeStatements {
	return TypeStatements{append([]DataFlowVariable(nil), m.keys...), append([]TypeStatement(nil), m.vals...)}
}

// ------------------------------------------------------------- DSL (model.kt)

func eqBool(v DataFlowVariable, constant bool) OperationStatement {
	if constant {
		return OperationStatement{v, EqTrue}
	}
	return OperationStatement{v, EqFalse}
}
func eqNull(v DataFlowVariable) OperationStatement    { return OperationStatement{v, EqNull} }
func notEqNull(v DataFlowVariable) OperationStatement { return OperationStatement{v, NotEqNull} }
func isNullableNonError(v DataFlowVariable) OperationStatement {
	return OperationStatement{v, IsNullableNonError}
}
func implies(condition OperationStatement, effect Statement) Implication {
	return Implication{condition, effect}
}
func typeEffect(t TypeStatement) Statement           { return Statement{IsType: true, Type: t} }
func operationEffect(o OperationStatement) Statement { return Statement{Operation: o} }

// valueNotEqSymbols is RealVariable valueNotEq symbols.
func valueNotEqSymbols(v *RealVariable, symbols []DfaSymbol) TypeStatement {
	var lower []DfaType
	for _, s := range symbols {
		t := DfaType{Kind: DfaSymbolType, Symbol: s}
		dup := false
		for _, x := range lower {
			if x == t {
				dup = true
				break
			}
		}
		if !dup {
			lower = append(lower, t)
		}
	}
	return TypeStatement{Variable: RealDFV(v), Lower: pvecOwned[DfaType, byValue[DfaType]](lower)}
}

// valueNotEqBool is RealVariable valueNotEq boolean.
func valueNotEqBool(v *RealVariable, b bool) TypeStatement {
	return TypeStatement{Variable: RealDFV(v), Lower: pvecOf[DfaType, byValue[DfaType]](DfaType{Kind: DfaBooleanLiteral, Bool: b})}
}

// typeEq is variable typeEq type: the statement holds type.refinedTypeForDataFlowOrSelf.
func typeEq(v DataFlowVariable, t sema.TypeId) TypeStatement {
	s := TypeStatement{Variable: v}
	if t.Kind() != sema.KError {
		s.Upper = pvecOf[sema.TypeId, byValue[sema.TypeId]](t.RefinedTypeForDataFlowOrSelf())
	}
	return s
}

// typeNotEq is variable typeNotEq type.
func typeNotEq(v DataFlowVariable, t sema.TypeId) TypeStatement {
	s := TypeStatement{Variable: v}
	if t.Kind() != sema.KError {
		s.Lower = pvecOf[DfaType, byValue[DfaType]](DfaType{Kind: DfaCone, Cone: t})
	}
	return s
}

// retain keeps the statements whose variable satisfies keep (in order).
func (m *TypeStatements) retain(keep func(DataFlowVariable) bool) {
	keys, vals := m.keys[:0], m.vals[:0]
	for i, k := range m.keys {
		if keep(k) {
			keys, vals = append(keys, k), append(vals, m.vals[i])
		}
	}
	m.keys, m.vals = keys, vals
}
