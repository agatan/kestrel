package calls

import "testing"

func TestTowerGroupOrdering(t *testing.T) {
	member, local := EmptyRootGroup.Member(), EmptyRootGroup.Local(0)
	implicit0, implicit1 := EmptyRootGroup.Implicit(0), EmptyRootGroup.Implicit(1)
	if !(member.Less(local) && local.Less(implicit0) && implicit0.Less(implicit1)) {
		t.Fatal("member < local < implicit(0) < implicit(1)")
	}
	if !implicit0.Member().Less(implicit0.Local(0)) || !StartTowerGroup().Less(QualifierOrClassifierTowerGroup()) || !implicit1.Less(LastTowerGroup()) {
		t.Fatal("nested ordering")
	}
	if !EmptyRootGroup.NonLocal(3).Equal(EmptyRootGroup.Implicit(3)) {
		t.Fatal("non-local and implicit groups of the same depth are equal")
	}
	if !member.Less(member.WithInvokeResolvePriority(InvokePriorityCommonInvoke)) {
		t.Fatal("member < member with common invoke priority")
	}
}
