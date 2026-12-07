package dfa

// Port of DfaVariables.kt and SmartcastStability.kt via crates/kestrel_resolve/src/dfa/variables.rs.

import (
	"fmt"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
)

// RealVariable is RealVariable: a storage in memory (a symbol with its receivers). Equality is
// structural (the symbol, implicitness and receivers; not the original type).
type RealVariable struct {
	symbol            DfaSymbol
	isImplicit        bool
	dispatchReceiver  *RealVariable
	extensionReceiver *RealVariable
	originalType      sema.TypeId
	hash              uint64
}

func NewRealVariable(symbol DfaSymbol, isImplicit bool, dispatch, extension *RealVariable, originalType sema.TypeId) *RealVariable {
	h := symbol.hash()
	if isImplicit {
		h = mix(h, 1)
	} else {
		h = mix(h, 2)
	}
	if dispatch != nil {
		h = mix(h, dispatch.hash)
	} else {
		h = mix(h, 3)
	}
	if extension != nil {
		h = mix(h, extension.hash)
	} else {
		h = mix(h, 5)
	}
	return &RealVariable{symbol, isImplicit, dispatch, extension, originalType, h}
}

// ImplicitRealVariable is a variable of an implicit receiver or context parameter.
func ImplicitRealVariable(symbol DfaSymbol, t sema.TypeId) *RealVariable {
	return NewRealVariable(symbol, true, nil, nil, t)
}

func (r *RealVariable) Symbol() DfaSymbol                { return r.symbol }
func (r *RealVariable) IsImplicit() bool                 { return r.isImplicit }
func (r *RealVariable) DispatchReceiver() *RealVariable  { return r.dispatchReceiver }
func (r *RealVariable) ExtensionReceiver() *RealVariable { return r.extensionReceiver }
func (r *RealVariable) OriginalType() sema.TypeId        { return r.originalType }
func (r *RealVariable) Hash() uint64                     { return r.hash }

func (r *RealVariable) Equal(o *RealVariable) bool {
	if r == o {
		return true
	}
	if r == nil || o == nil {
		return false
	}
	return r.hash == o.hash && r.symbol == o.symbol && r.isImplicit == o.isImplicit &&
		r.dispatchReceiver.Equal(o.dispatchReceiver) && r.extensionReceiver.Equal(o.extensionReceiver)
}

// mapReceivers is r with f applied to its receivers.
func (r *RealVariable) mapReceivers(f func(*RealVariable) *RealVariable) *RealVariable {
	var d, e *RealVariable
	if r.dispatchReceiver != nil {
		d = f(r.dispatchReceiver)
	}
	if r.extensionReceiver != nil {
		e = f(r.extensionReceiver)
	}
	return NewRealVariable(r.symbol, r.isImplicit, d, e, r.originalType)
}

// Stability is getStability(flow, targetTypes).
func (r *RealVariable) Stability(flow *Flow, h Host) hir.SmartcastStability {
	if !r.isImplicit {
		decl := h.VariableDeclInfo(r.symbol)
		stability := propertyStabilityOf(decl)
		features := h.Features()
		if features.UnstableSmartcastOnDelegatedProperties && decl.Kind == DeclProperty && decl.Property.IsDelegatedMember {
			return hir.DelegatedProperty
		}
		if s, ok := stability.inherentInstability(); ok {
			return s
		}
		if stability == stabilityPublicOpenVal && r.dispatchReceiver != nil && !r.dispatchReceiver.hasFinalType(flow, h) {
			return hir.PropertyWithGetter
		}
		if (stability == stabilityPublicFinalVal || stability == stabilityPublicOpenVal) && !h.IsInCurrentOrFriendModule(r.symbol) &&
			!(features.AllowSmartCastsOnValueClassUnderlyingProperties && h.IsValueClassUnderlyingProperty(r.symbol)) {
			return hir.AlienPublicProperty
		}
		// Members of unstable values should always be unstable, as the receiver could've changed.
		if d := r.dispatchReceiver; d != nil {
			if s := d.Stability(flow, h); s != hir.StableValue {
				return s
			}
		}
	}
	return hir.StableValue
}

func (r *RealVariable) hasFinalType(flow *Flow, h Host) bool {
	if isFinalType(r.originalType, h) {
		return true
	}
	s, ok := flow.TypeStatement(RealDFV(r))
	if !ok {
		return false
	}
	for _, t := range s.Upper.Items() {
		if isFinalType(t, h) {
			return true
		}
	}
	return false
}

func (r *RealVariable) String() string {
	var b strings.Builder
	if r.isImplicit {
		if r.symbol.Kind == SymCallable {
			b.WriteString("context@")
		} else {
			b.WriteString("this@")
		}
	}
	switch r.symbol.Kind {
	case SymClass:
		b.WriteString(r.symbol.Class.ClassId().String())
	default:
		b.WriteString(RenderCallableId(r.symbol.Callable))
	}
	switch {
	case r.dispatchReceiver != nil && r.extensionReceiver != nil:
		fmt.Fprintf(&b, "(%s, %s)", r.dispatchReceiver, r.extensionReceiver)
	case r.dispatchReceiver != nil:
		fmt.Fprintf(&b, "(%s)", r.dispatchReceiver)
	case r.extensionReceiver != nil:
		fmt.Fprintf(&b, "(%s)", r.extensionReceiver)
	}
	return b.String()
}

// RenderCallableId renders the callable id of a variable symbol (locals as <local>/name).
func RenderCallableId(c sema.CallableSymbol) string {
	d := c.Data()
	if d.Origin.Kind == sema.OriginLocal {
		return "<local>/" + d.Id.Name.String()
	}
	pkg := d.Id.Package.SlashString()
	if d.Id.Class != 0 {
		return pkg + "/" + d.Id.Class.Relative().String() + "." + d.Id.Name.String()
	}
	return pkg + "/" + d.Id.Name.String()
}

type propertyStability uint8

const (
	stabilityPrivateOrConstVal propertyStability = iota
	stabilityPublicFinalVal
	stabilityPublicOpenVal
	stabilityCapturedVariable
	stabilityExpectProperty
	stabilityPropertyWithGetter
	stabilityMutableProperty
	stabilityDelegatedProperty
)

func (s propertyStability) inherentInstability() (hir.SmartcastStability, bool) {
	switch s {
	case stabilityCapturedVariable:
		return hir.CapturedVariable, true
	case stabilityExpectProperty:
		return hir.ExpectProperty, true
	case stabilityPropertyWithGetter:
		return hir.PropertyWithGetter, true
	case stabilityMutableProperty:
		return hir.MutableProperty, true
	case stabilityDelegatedProperty:
		return hir.DelegatedProperty, true
	}
	return hir.StableValue, false
}

func propertyStabilityOf(d VariableDeclInfo) propertyStability {
	switch d.Kind {
	case DeclBackingField:
		if d.IsVal {
			return stabilityPrivateOrConstVal
		}
		return stabilityMutableProperty
	case DeclField:
		if d.IsVal {
			return stabilityPublicFinalVal
		}
		return stabilityMutableProperty
	case DeclProperty:
		p := d.Property
		switch {
		case p.IsExpect:
			return stabilityExpectProperty
		case p.IsDelegated:
			return stabilityDelegatedProperty
		case p.IsLocal:
			// Local vars are only sometimes unstable (when there are concurrent assignments).
			if !p.IsVar {
				return stabilityPrivateOrConstVal
			}
			return stabilityCapturedVariable
		case p.IsVar || p.IsLateinit:
			return stabilityMutableProperty
		case p.IsInstanceExtension || p.HasCustomGetter:
			return stabilityPropertyWithGetter
		case p.IsPrivate:
			return stabilityPrivateOrConstVal
		case p.IsFinal:
			return stabilityPublicFinalVal
		}
		return stabilityPublicOpenVal
	}
	return stabilityPrivateOrConstVal
}

// isFinalType is ConeKotlinType.isFinal(session).
func isFinalType(t sema.TypeId, h Host) bool {
	x := h.Ctx()
	d := t.Value()
	switch d.Kind {
	case sema.KFlexible, sema.KDynamic, sema.KDefinitelyNotNull:
		return isFinalType(d.Lower, h)
	case sema.KClass:
		e := x.FullyExpandedType(t)
		if e.Kind() != sema.KClass {
			return false
		}
		info, ok := x.Env.ClassInfo(e.ClassId())
		return ok && info.Modality() == sema.Final
	case sema.KTypeParameter:
		for _, b := range x.Env.TypeParameterBounds(d.Param) {
			if isFinalType(b, h) {
				return true
			}
		}
	case sema.KIntersection:
		for _, y := range d.Types() {
			if isFinalType(y, h) {
				return true
			}
		}
	case sema.KCaptured:
		for _, y := range d.Constructor.Supertypes() {
			if isFinalType(y, h) {
				return true
			}
		}
	case sema.KIntegerLiteral:
		return true
	}
	return false
}

// DataFlowVariable is DataFlowVariable: a RealVariable (Real non-nil) or SyntheticVariable(fir)
// (Synthetic).
type DataFlowVariable struct {
	Real      *RealVariable
	Synthetic ExprRef
}

func RealDFV(r *RealVariable) DataFlowVariable { return DataFlowVariable{Real: r} }
func SyntheticDFV(e ExprRef) DataFlowVariable  { return DataFlowVariable{Synthetic: e} }
func (v DataFlowVariable) IsReal() bool        { return v.Real != nil }
func (v DataFlowVariable) IsSynthetic() bool   { return v.Real == nil }
func (v DataFlowVariable) Equal(o DataFlowVariable) bool {
	if v.Real != nil || o.Real != nil {
		return v.Real.Equal(o.Real)
	}
	return v.Synthetic == o.Synthetic
}

func (v DataFlowVariable) Hash() uint64 {
	if v.Real != nil {
		return v.Real.hash
	}
	return mix(7, uint64(v.Synthetic))
}

func (v DataFlowVariable) String() string {
	if v.Real != nil {
		return v.Real.String()
	}
	return fmt.Sprintf("#%d", v.Synthetic)
}

// OriginalType is originalType.
func (v DataFlowVariable) OriginalType(h Host) sema.TypeId {
	if v.Real != nil {
		return v.Real.originalType
	}
	return typeOf(h, v.Synthetic)
}

// unwrapFn is the unwrap of DataFlowVariable.of: for the variable of fir itself
// (inReceivers false) and of its receivers; nil aborts the whole operation.
type unwrapFn func(v *RealVariable, inReceivers bool) *RealVariable

// dataFlowVariableOf is DataFlowVariable.of(fir, unwrap, unwrapInReceivers).
func dataFlowVariableOf(h Host, fir ExprRef, unwrap unwrapFn) (DataFlowVariable, bool) {
	return dataFlowVariableOfInner(h, fir, false, unwrap)
}

func dataFlowVariableOfInner(h Host, fir ExprRef, inReceivers bool, unwrap unwrapFn) (DataFlowVariable, bool) {
	unwrapped, ok := unwrapElement(h, fir)
	if !ok {
		return DataFlowVariable{}, false
	}
	shape := h.Shape(unwrapped)
	var symbol DfaSymbol
	hasSymbol, isImplicit, hasReceivers := false, false, false
	switch shape.Kind {
	case ShapeThisReceiver:
		symbol, hasSymbol, isImplicit = shape.Bound, shape.HasBound, true
	case ShapeResolvedQualifier:
		if shape.Class != 0 {
			symbol, hasSymbol = ClassSym(shape.Class), true
		}
	case ShapeResolvable:
		hasReceivers = true
		if shape.HasCallee {
			c := shape.Callee
			isImplicit = c.IsContextParameter
			if isImplicit || c.Symbol.Kind == SymClass || c.IsVariable {
				symbol, hasSymbol = c.Symbol, true
			}
		}
	case ShapeWhenSubject:
		// FirWhenSubjectExpression is a FirPropertyAccessExpression of the subject variable.
		if shape.HasCallee {
			symbol, hasSymbol = shape.Callee.Symbol, true
		}
	}
	if !hasSymbol {
		return SyntheticDFV(unwrapped), true
	}
	var receivers [2]*RealVariable
	if hasReceivers {
		for i, r := range [2]struct {
			e  ExprRef
			ok bool
		}{{shape.DispatchReceiver, shape.HasDispatch}, {shape.ExtensionReceiver, shape.HasExtension}} {
			if !r.ok {
				continue
			}
			v, ok := dataFlowVariableOfInner(h, r.e, true, unwrap)
			if !ok {
				return DataFlowVariable{}, false
			}
			if v.Real == nil {
				return SyntheticDFV(unwrapped), true
			}
			receivers[i] = v.Real
		}
	}
	v := NewRealVariable(symbol, isImplicit, receivers[0], receivers[1], typeOf(h, unwrapped))
	u := unwrap(v, inReceivers)
	if u == nil {
		return DataFlowVariable{}, false
	}
	return RealDFV(u), true
}

// unwrapElement is FirExpression.unwrapElement() (false: a safe call without an expression
// selector).
func unwrapElement(h Host, e ExprRef) (ExprRef, bool) {
	for {
		s := h.Shape(e)
		switch s.Kind {
		case ShapeSmartCast, ShapeCheckedSafeCallSubject, ShapeCheckNotNull, ShapeDesugaredAssignmentValueReference:
			e = s.Original
		case ShapeSafeCall:
			if !s.HasSelector {
				return 0, false
			}
			e = s.Selector
		default:
			return e, true
		}
	}
}

// unwrapSmartcastExpression is unwrapSmartcastExpression().
func unwrapSmartcastExpression(h Host, e ExprRef) ExprRef {
	for {
		s := h.Shape(e)
		if s.Kind != ShapeSmartCast {
			return e
		}
		e = s.Original
	}
}
