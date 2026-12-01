package inference

// Regression tests of the Phase 7 review: fork resolution over several forks, forks found while
// incorporating a fork branch, the proper type caches and nested transactions.

import (
	"testing"

	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

func invOf(args ...sema.TypeId) sema.TypeId {
	x := components(ts.Kotlin23).NewSystem(nil).Ctx()
	ts := make([]sema.TypeId, len(args))
	for i, a := range args {
		ts[i] = gen("test/Inv", a)
	}
	return x.IntersectTypes(ts)
}

// {Inv<Int> & Inv<String>} <: Inv<T> and {Inv<String> & Inv<Long>} <: Inv<T>: T = String is
// the only branch combination without contradiction.
func TestForksAreResolvedTogether(t *testing.T) {
	s := components(ts.Kotlin23).NewSystem(nil)
	tt := tp("T")
	k := newCall(s, tt)
	k.argument(s, invOf(cty("kotlin/Int"), cty("kotlin/String")), gen("test/Inv", tpt(tt)), 0)
	k.argument(s, invOf(cty("kotlin/String"), cty("kotlin/Long")), gen("test/Inv", tpt(tt)), 1)
	if n := len(s.CurrentStorage().ConstraintsFromAllForkPoints); n != 2 || s.HasContradiction() {
		t.Fatalf("%d fork points, contradiction %v", n, s.HasContradiction())
	}
	if s.AreThereContradictionsInForks() {
		t.Fatal("the forks have a consistent solution")
	}
	s.AsConstraintSystemCompleterContext()
	s.Complete(CompletionFull, k.subst(s, tpt(tt)), &lambdaHost{vars: k.vars}, false)
	if s.HasContradiction() {
		t.Fatalf("contradiction: %v", s.Errors())
	}
	if got := fixedOf(t, s, k.vars[0]); got != cty("kotlin/String") {
		t.Fatalf("T = %s", sema.RenderType(got))
	}
}

// T <: Inv<U> and {Inv<W> & Inv<Long>} <: Inv<T> with W = {Inv<Int> & Inv<String>}: the branch
// T = W (T = Long contradicts the upper constraint) incorporates W <: Inv<U>, a fork of its own
// that must be resolved too (U = Int).
func TestForkFoundInForkBranchIsResolved(t *testing.T) {
	s := components(ts.Kotlin23).NewSystem(nil)
	tt, uu := tp("T"), tp("U")
	k := newCall(s, tt, uu)
	s.AddSubtypeConstraint(k.subst(s, tpt(tt)), gen("test/Inv", k.subst(s, tpt(uu))), Position(PosSimpleConstraintSystem))
	w := invOf(cty("kotlin/Int"), cty("kotlin/String"))
	k.argument(s, invOf(w, cty("kotlin/Long")), gen("test/Inv", tpt(tt)), 0)
	s.ResolveForkPointsConstraints()
	vc, _ := s.NotFixedTypeVariables().Get(k.vars[1])
	found := false
	for _, c := range vc.Constraints().Items {
		found = found || (c.Kind == Equality && c.Type == cty("kotlin/Int"))
	}
	if !found || len(s.CurrentStorage().ConstraintsFromAllForkPoints) != 0 {
		t.Fatalf("the fork of the branch was not resolved: %v", vc.Constraints().Items)
	}
	s.AsConstraintSystemCompleterContext()
	s.Complete(CompletionFull, k.subst(s, tpt(tt)), &lambdaHost{vars: k.vars}, false)
	if s.HasContradiction() {
		t.Fatalf("contradiction: %v", s.Errors())
	}
	if got := fixedOf(t, s, k.vars[1]); got != cty("kotlin/Int") {
		t.Fatalf("U = %s", sema.RenderType(got))
	}
}

// Registering a variable invalidates a type cached as proper, and rolling the registration back
// invalidates a type cached as not proper.
func TestProperTypeCacheFollowsRegistration(t *testing.T) {
	s := components(ts.Kotlin23).NewSystem(nil)
	s.RegisterVariable(NewTypeParameterBasedTypeVariable(tp("A")))
	v := NewTypeParameterBasedTypeVariable(tp("B"))
	vt := sema.TypeVariableType(v, false)
	if !s.IsProperType(vt) {
		t.Fatal("a type of an unregistered variable is proper")
	}
	s.RegisterVariable(v)
	if s.IsProperType(vt) {
		t.Fatal("a type of a registered variable is not proper")
	}
	w := NewTypeParameterBasedTypeVariable(tp("C"))
	wt := sema.TypeVariableType(w, false)
	tx := s.PrepareTransaction()
	s.RegisterVariable(w)
	if s.IsProperType(wt) {
		t.Fatal("registered in the transaction: not proper")
	}
	s.RollbackTransaction(tx)
	if !s.IsProperType(wt) {
		t.Fatal("rolled back: proper again")
	}
}

// A variable registered by a committed inner transaction is removed by the rollback of the
// outer one.
func TestNestedTransactionRegistrationRollsBack(t *testing.T) {
	s := components(ts.Kotlin23).NewSystem(nil)
	v := NewTypeParameterBasedTypeVariable(tp("A"))
	outer := s.PrepareTransaction()
	inner := s.PrepareTransaction()
	s.RegisterVariable(v)
	s.CloseTransaction(inner)
	s.RollbackTransaction(outer)
	if s.NotFixedTypeVariables().Has(v) || len(s.AllTypeVariables()) != 0 {
		t.Fatal("the variable of the inner transaction survived the outer rollback")
	}
	s.RegisterVariable(v)
}

// Closing an outer transaction before an inner one that recorded no constraint counts (no not
// fixed variables) is detected (review of Phase 12 part 3).
func TestEmptyNestedTransactionsCloseInOrder(t *testing.T) {
	s := components(ts.Kotlin23).NewSystem(nil)
	outer := s.PrepareTransaction()
	_ = s.PrepareTransaction()
	defer func() {
		if recover() == nil {
			t.Fatal("closing the outer transaction first did not panic")
		}
	}()
	s.CloseTransaction(outer)
}
