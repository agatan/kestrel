package calls

import (
	"fmt"
	"os"

	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
)

// The invoke receiver task of a call without explicit receiver looks for a variable, property,
// field or classifier named as the called function, whose invoke the call could be: W0 found
// 99.97-100% of these tasks find nothing (3.5-7.7% of the CPU). invokeReceiverMayExist
// answers false only when no scope of the tower the task walks can have such a declaration of
// that name (Wave 2 W2c); the task is then not made. Anything it does not index answers true.
// KESTREL_VERIFY_TOWER_FUSION=1 makes the task anyway and panics if a task predicted empty finds
// something.

// VerifyTowerFusion (KESTREL_VERIFY_TOWER_FUSION=1; tests set it) checks the predictions.
var VerifyTowerFusion = os.Getenv("KESTREL_VERIFY_TOWER_FUSION") != ""

func invokeReceiverMayExist(h Host, n *towerDataElementsForName, name sema.Name) bool {
	if len(n.locals) > 0 {
		return true // the local scopes holding name (fill keeps only those)
	}
	ss := h.Session()
	for d := range len(n.nonLocalInnerFirst) {
		e := n.nonLocal(d)
		if len(e.ContextParameterGroup) > 0 {
			return true
		}
		if e.Scope.Kind != 0 && scopeMayHaveVariableOrClassifier(h, &e.Scope, name) {
			return true
		}
		if v := e.ImplicitReceiver; v != nil && receiverMayHaveVariable(ss, v, name) {
			return true
		}
	}
	return false
}

func scopeMayHaveVariableOrClassifier(h Host, s *towerdata.Scope, name sema.Name) bool {
	switch s.Kind {
	case towerdata.LocalScopeKind:
		return s.Local.MayContainName(name)
	case towerdata.MemberScope:
		return s.Member == nil || namesMayHave(s.Member, name)
	case towerdata.ClassifierScope:
		ss := h.Session()
		return s.Classifier.MayHaveVariableOrClassifier(ss.Resolver, ss.SessionId, name)
	}
	return true
}

// receiverMayHaveVariable: the members of the receiver's type (also of its type before a smart
// cast) may have a property named name, or a getter a synthetic property of that name comes
// from.
func receiverMayHaveVariable(ss *Session, v *towerdata.ImplicitValue, name sema.Name) bool {
	if typeScopeMayHaveVariable(v.ImplicitScope(ss.Scopes), name) {
		return true
	}
	return v.Type() != v.OriginalType() && typeScopeMayHaveVariable(ss.Scopes.TypeScope(v.OriginalType(), memberscope.CalculatorDoNothing), name)
}

// explicitReceiverMayHaveVariable: the scopes processMembers searches for the receiver (its
// member scope, and the scope of its type before a stable smart cast) may have a property of
// the name.
func explicitReceiverMayHaveVariable(h Host, recv *receiverValue, name sema.Name) bool {
	if typeScopeMayHaveVariable(recv.memberScope(h), name) {
		return true
	}
	if original := recv.originalIfStableSmartCast(h); original != nil {
		if ot, ok := atomExprType(h, original); ok {
			return typeScopeMayHaveVariable(h.Session().Scopes.TypeScope(ot, memberscope.CalculatorDoNothing), name)
		}
		return true
	}
	return false
}

func typeScopeMayHaveVariable(s memberscope.TypeScope, name sema.Name) bool {
	if s == nil || namesMayHave(s, name) {
		return true
	}
	for _, g := range memberscope.PossibleGetMethodNames(name) {
		if _, ok := s.CallableNames()[g]; ok {
			return true
		}
	}
	return false
}

// namesMayHave: the scope's callable or classifier names have name (FirContainingNamesAwareScope:
// a scope returns only declarations of the names it lists), or it answers for any name.
func namesMayHave(s memberscope.NamesAwareScope, name sema.Name) bool {
	if _, dynamic := s.(*memberscope.DynamicScope); dynamic {
		return true
	}
	if _, ok := s.CallableNames()[name]; ok {
		return true
	}
	_, ok := s.ClassifierNames()[name]
	return ok
}

// checkPredictedEmpty panics when a task invokeReceiverMayExist predicted empty found
// something (KESTREL_VERIFY_TOWER_FUSION).
func checkPredictedEmpty(t *towerTask, name sema.Name) {
	if c := t.collector; c.touched || len(c.candidates) != 0 || c.MetInapplicableCandidate || len(c.ForwardedDiagnostics) != 0 {
		panic(fmt.Sprintf("calls: the invoke receiver task of %v was predicted empty but found %d candidates", name, len(c.candidates)))
	}
}

// VerifyHierarchy (KESTREL_VERIFY_HIERARCHY=1; tests set it) checks the answers taken from the
// class hierarchy cache against the walks they replace (Wave 2 W3b).
var VerifyHierarchy = os.Getenv("KESTREL_VERIFY_HIERARCHY") != ""
