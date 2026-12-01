package calls

// Port of crates/ktrs_resolve/src/calls/integer_operators.rs (FirIntegerConstantOperatorScope,
// the wrapped integer operators of integer literal operator types).

import (
	"slices"
	"sync"

	"github.com/agatan/ktrs/go/internal/resolve/memberscope"
	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

var (
	binaryIntegerOperators   = []string{"plus", "minus", "times", "div", "rem", "and", "or", "xor", "shl", "shr", "ushr"}
	unaryIntegerOperators    = []string{"inv", "unaryPlus", "unaryMinus"}
	binaryWithSignedArgument = []string{"shl", "shr", "ushr"}
)

type wrappedOperator struct {
	original   sema.CallableSymbol
	isUnsigned bool
}

type scopeKeyUnsigned struct {
	ss         *memberscope.ScopeSession
	isUnsigned bool
}

var integerOperators struct {
	mu sync.Mutex
	// wrapped: wrapper -> (original, isUnsigned) (originalForWrappedIntegerOperator).
	wrapped  map[sema.CallableSymbol]wrappedOperator
	wrappers map[wrappedOperator]sema.CallableSymbol
	scopes   map[scopeKeyUnsigned]memberscope.TypeScope
}

// originalForWrappedIntegerOperator (0: not a wrapper).
func originalForWrappedIntegerOperator(s sema.CallableSymbol) sema.CallableSymbol {
	if w := wrappedOperators.Get(s); w != nil {
		return w.original
	}
	return 0
}

// wrappedOperators is integerOperators.wrapped for lock-free reads (they happen for every
// candidate), written under the mutex.
var wrappedOperators sema.DenseTable[sema.CallableSymbol, wrappedOperator]

// isWrappedIntegerOperator is isWrappedIntegerOperator().
func isWrappedIntegerOperator(s sema.CallableSymbol) bool {
	return originalForWrappedIntegerOperator(s) != 0
}

// isWrappedIntegerOperatorForUnsignedType is isWrappedIntegerOperatorForUnsignedType().
func isWrappedIntegerOperatorForUnsignedType(s sema.CallableSymbol) bool {
	w := wrappedOperators.Get(s)
	return w != nil && w.isUnsigned
}

// integerConstantOperatorScope is getOrBuildScopeForIntegerConstantOperatorType(session, type)
// (nil: not an integer literal type).
func integerConstantOperatorScope(ss *memberscope.ScopeSession, t sema.TypeId) memberscope.TypeScope {
	if t.Kind() != sema.KIntegerLiteral {
		return nil
	}
	lit := t.Data().Lit
	if !lit.IsOperatorResult {
		panic("calls: ILT should not be in receiver position")
	}
	key := scopeKeyUnsigned{ss, lit.IsUnsigned}
	integerOperators.mu.Lock()
	if s, ok := integerOperators.scopes[key]; ok {
		integerOperators.mu.Unlock()
		return s
	}
	integerOperators.mu.Unlock()
	ids := sema.StandardClassIDs()
	baseClass := ids.Int
	if lit.IsUnsigned {
		baseClass = ids.UInt
	}
	base := ss.TypeScope(sema.ClassType(baseClass, nil, false), memberscope.CalculatorDoNothing)
	if base == nil {
		base = memberscope.EmptyTypeScope
	}
	scope := &integerConstantOperatorScope_{base: base, isUnsigned: lit.IsUnsigned, mapped: map[sema.Name]sema.CallableSymbol{}}
	integerOperators.mu.Lock()
	defer integerOperators.mu.Unlock()
	if integerOperators.scopes == nil {
		integerOperators.scopes = map[scopeKeyUnsigned]memberscope.TypeScope{}
	}
	if s, ok := integerOperators.scopes[key]; ok {
		return s
	}
	integerOperators.scopes[key] = scope
	return scope
}

// integerConstantOperatorScope_ is FirIntegerConstantOperatorScope.
type integerConstantOperatorScope_ struct {
	base       memberscope.TypeScope
	isUnsigned bool
	mu         sync.Mutex
	// mapped: name -> wrapped operator (0: none).
	mapped map[sema.Name]sema.CallableSymbol
}

func (s *integerConstantOperatorScope_) wrapIntOperator(original sema.CallableSymbol) sema.CallableSymbol {
	key := wrappedOperator{original, s.isUnsigned}
	integerOperators.mu.Lock()
	if w, ok := integerOperators.wrappers[key]; ok {
		integerOperators.mu.Unlock()
		return w
	}
	integerOperators.mu.Unlock()
	o := original.Data()
	session := o.Origin.Session
	w := sema.AllocCallable(sema.CallableFunction, o.Id, sema.Origin{Kind: sema.OriginSynthetic, Session: session, Synthetic: sema.SynOther}, func(d *sema.CallableData) {
		d.DispatchClass, d.DispatchReceiverType, d.TypeParameters, d.Original = o.DispatchClass, o.DispatchReceiverType, o.TypeParameters, original
		if st, ok := o.Status.Get(); ok {
			d.Status.Set(st)
		}
		if sig, ok := o.Signature.Get(); ok {
			d.Signature.Set(sig)
		}
		as, _ := o.Annotations.Get()
		d.Annotations.Set(as)
		d.ReturnType.Set(ts.CreateIntegerLiteralOperator(s.isUnsigned, false))
	})
	integerOperators.mu.Lock()
	defer integerOperators.mu.Unlock()
	if integerOperators.wrapped == nil {
		integerOperators.wrapped, integerOperators.wrappers = map[sema.CallableSymbol]wrappedOperator{}, map[wrappedOperator]sema.CallableSymbol{}
	}
	if existing, ok := integerOperators.wrappers[key]; ok {
		return existing
	}
	integerOperators.wrapped[w] = key
	wrappedOperators.Set(w, &key)
	integerOperators.wrappers[key] = w
	return w
}

func (s *integerConstantOperatorScope_) ProcessFunctionsByName(name sema.Name, p func(sema.CallableSymbol)) {
	n := name.String()
	isUnary := !s.isUnsigned && slices.Contains(unaryIntegerOperators, n)
	isBinary := slices.Contains(binaryIntegerOperators, n)
	if !isUnary && !isBinary {
		s.base.ProcessFunctionsByName(name, p)
		return
	}
	requiresUnsignedOperand := s.isUnsigned && !slices.Contains(binaryWithSignedArgument, n)
	s.mu.Lock()
	wrapped, cached := s.mapped[name]
	s.mu.Unlock()
	if !cached {
		var all []sema.CallableSymbol
		s.base.ProcessFunctionsByName(name, func(f sema.CallableSymbol) { all = append(all, f) })
		ids := sema.StandardClassIDs()
		want := ids.Int
		if requiresUnsignedOperand {
			want = ids.UInt
		}
		for _, f := range all {
			if !isUnary {
				ps := signatureOf(f).ValueParameters
				if len(ps) == 0 {
					continue
				}
				t := ps[0].Type
				if t.Kind() != sema.KClass || t.ClassId() != want || t.IsMarkedNullable() {
					continue
				}
			}
			wrapped = s.wrapIntOperator(f)
			break
		}
		s.mu.Lock()
		s.mapped[name] = wrapped
		s.mu.Unlock()
	}
	if wrapped != 0 {
		p(wrapped)
	}
	s.base.ProcessFunctionsByName(name, p)
}

func (s *integerConstantOperatorScope_) ProcessPropertiesByName(name sema.Name, p func(sema.CallableSymbol)) {
	s.base.ProcessPropertiesByName(name, p)
}
func (s *integerConstantOperatorScope_) ProcessDeclaredConstructors(p func(sema.CallableSymbol)) {
	s.base.ProcessDeclaredConstructors(p)
}
func (s *integerConstantOperatorScope_) ProcessClassifiersByNameWithSubstitution(sema.Name, func(memberscope.ClassifierSymbol, *memberscope.Substitutor)) {
}
func (s *integerConstantOperatorScope_) MayContainName(name sema.Name) bool {
	return s.base.MayContainName(name)
}
func (s *integerConstantOperatorScope_) CallableNames() memberscope.NameSet {
	return s.base.CallableNames()
}
func (s *integerConstantOperatorScope_) ClassifierNames() memberscope.NameSet {
	return memberscope.NameSet{}
}
func (s *integerConstantOperatorScope_) HasDefinitelyNoStaticMembers() bool { return false }
func (s *integerConstantOperatorScope_) ProcessDirectOverriddenFunctionsWithBaseScope(sema.CallableSymbol,
	func(sema.CallableSymbol, memberscope.TypeScope) memberscope.ProcessorAction) memberscope.ProcessorAction {
	return memberscope.None
}
func (s *integerConstantOperatorScope_) ProcessDirectOverriddenPropertiesWithBaseScope(sema.CallableSymbol,
	func(sema.CallableSymbol, memberscope.TypeScope) memberscope.ProcessorAction) memberscope.ProcessorAction {
	return memberscope.None
}
func (s *integerConstantOperatorScope_) Describe() string {
	if s.isUnsigned {
		return "IntegerConstantOperatorScope(unsigned = true)"
	}
	return "IntegerConstantOperatorScope(unsigned = false)"
}
