package calls

// Port of TowerGroup.kt via crates/kestrel_resolve/src/calls/tower/group.rs (the debug kinds of
// upstream, DEBUG = false, are not kept: only the bit code is compared).

import "fmt"

// towerGroupKind is TowerGroupKind (index and, for WithDepth kinds, the depth).
type towerGroupKind struct {
	index    uint64
	depth    uint32
	hasDepth bool
}

var (
	kindStart                               = towerGroupKind{index: 0}
	kindQualifierOrClassifier               = towerGroupKind{index: 1}
	kindMember                              = towerGroupKind{index: 4}
	kindInvokeExtensionWithImplicitReceiver = towerGroupKind{index: 5}
	kindQualifierValue                      = towerGroupKind{index: 9}
	kindLast                                = towerGroupKind{index: 0b1111}
)

func kindTopPrioritized(d int) towerGroupKind       { return towerGroupKind{3, uint32(d), true} }
func kindLocal(d int) towerGroupKind                { return towerGroupKind{6, uint32(d), true} }
func kindImplicitOrNonLocal(d int) towerGroupKind   { return towerGroupKind{7, uint32(d), true} }
func kindContextReceiverGroup(d int) towerGroupKind { return towerGroupKind{8, uint32(d), true} }

// InvokeResolvePriority is InvokeResolvePriority (declaration order is the comparison order).
type InvokeResolvePriority uint8

const (
	InvokePriorityNone InvokeResolvePriority = iota
	InvokePriorityInvokeReceiver
	InvokePriorityCommonInvoke
	InvokePriorityInvokeExtension
)

const (
	kindSizeBits  = 4
	depthMask     = 0xFFFF
	depthSizeBits = 16
	usedBitsMask  = 0b111111
	totalBits     = 64
	// usableBits is numberOfLeadingZeros(USED_BITS_MASK).
	usableBits = 58
	// noReceiverGroup: receiverGroup == null (no valid code has all used-bits set).
	noReceiverGroup = ^uint64(0)
)

func subscript(code uint64, k towerGroupKind) uint64 {
	used := uint32(code & usedBitsMask)
	if k.hasDepth {
		kindUsed := used + kindSizeBits
		depthUsed := kindUsed + depthSizeBits
		if k.depth > depthMask {
			panic(fmt.Sprintf("calls: depth overflow: requested: %d, allowed: %d", k.depth, depthMask))
		}
		if depthUsed > usableBits {
			panic(fmt.Sprintf("calls: BitGroup overflow: newUsedBits: %d, original: %b, usedBits: %d", depthUsed, code, used))
		}
		return code | k.index<<(totalBits-kindUsed) | uint64(k.depth)<<(totalBits-depthUsed) | uint64(depthUsed)
	}
	newUsed := used + kindSizeBits
	if newUsed > usableBits {
		panic("calls: BitGroup overflow")
	}
	return code | k.index<<(totalBits-newUsed) | uint64(newUsed)
}

// TowerGroup is TowerGroup.
type TowerGroup struct {
	code                  uint64
	invokeResolvePriority InvokeResolvePriority
	// receiverGroup is the code of the receiverGroup (a trivial group with INVOKE_RECEIVER
	// priority), or noReceiverGroup.
	receiverGroup uint64
}

func rootGroup(p InvokeResolvePriority) TowerGroup { return TowerGroup{0, p, noReceiverGroup} }

var (
	EmptyRootGroup                  = rootGroup(InvokePriorityNone)
	EmptyRootGroupForInvokeReceiver = rootGroup(InvokePriorityInvokeReceiver)
)

func StartTowerGroup() TowerGroup { return EmptyRootGroup.kindOf(kindStart) }
func QualifierOrClassifierTowerGroup() TowerGroup {
	return EmptyRootGroup.kindOf(kindQualifierOrClassifier)
}
func QualifierValueTowerGroup() TowerGroup { return EmptyRootGroup.kindOf(kindQualifierValue) }
func LastTowerGroup() TowerGroup           { return EmptyRootGroup.kindOf(kindLast) }

func (g TowerGroup) kindOf(k towerGroupKind) TowerGroup {
	return TowerGroup{subscript(g.code, k), g.invokeResolvePriority, g.receiverGroup}
}

func (g TowerGroup) Member() TowerGroup { return g.kindOf(kindMember) }
func (g TowerGroup) InvokeExtensionWithImplicitReceiver() TowerGroup {
	return g.kindOf(kindInvokeExtensionWithImplicitReceiver)
}
func (g TowerGroup) Local(depth int) TowerGroup    { return g.kindOf(kindLocal(depth)) }
func (g TowerGroup) Implicit(depth int) TowerGroup { return g.kindOf(kindImplicitOrNonLocal(depth)) }
func (g TowerGroup) NonLocal(depth int) TowerGroup { return g.kindOf(kindImplicitOrNonLocal(depth)) }
func (g TowerGroup) ContextReceiverGroup(depth int) TowerGroup {
	return g.kindOf(kindContextReceiverGroup(depth))
}
func (g TowerGroup) TopPrioritized(depth int) TowerGroup { return g.kindOf(kindTopPrioritized(depth)) }

func (g TowerGroup) InvokeResolvePriority() InvokeResolvePriority { return g.invokeResolvePriority }

// InvokeReceiver is InvokeReceiver(receiverGroup, invokeResolvePriority).
func (g TowerGroup) InvokeReceiver(receiver TowerGroup, p InvokeResolvePriority) TowerGroup {
	if receiver.invokeResolvePriority != InvokePriorityInvokeReceiver {
		panic(fmt.Sprintf("calls: receivers for invoke should be resolved with INVOKE_RECEIVER, but %d found", receiver.invokeResolvePriority))
	}
	if p == InvokePriorityNone || p == InvokePriorityInvokeReceiver {
		panic("calls: invokeResolvePriority should be non-trivial when receiverGroup is specified")
	}
	if receiver.receiverGroup != noReceiverGroup {
		panic("calls: receiverGroup should be trivial")
	}
	return TowerGroup{g.code, p, receiver.code}
}

// WithInvokeResolvePriority is InvokeResolvePriority(invokeResolvePriority).
func (g TowerGroup) WithInvokeResolvePriority(p InvokeResolvePriority) TowerGroup {
	if p == InvokePriorityNone {
		return g
	}
	return TowerGroup{g.code, p, noReceiverGroup}
}

// Equal is equals (a missing receiver group matches any).
func (g TowerGroup) Equal(o TowerGroup) bool {
	if g.code != o.code || g.invokeResolvePriority != o.invokeResolvePriority {
		return false
	}
	return g.receiverGroup == noReceiverGroup || o.receiverGroup == noReceiverGroup || g.receiverGroup == o.receiverGroup
}

func cmpU64(a, b uint64) int {
	switch {
	case a < b:
		return -1
	case a > b:
		return 1
	}
	return 0
}

// Compare is compareTo.
func (g TowerGroup) Compare(o TowerGroup) int {
	if g.receiverGroup == noReceiverGroup && o.receiverGroup == noReceiverGroup && g.invokeResolvePriority == InvokePriorityNone &&
		o.invokeResolvePriority == InvokePriorityNone {
		return cmpU64(g.code, o.code)
	}
	rc, orc := g.receiverGroup, o.receiverGroup
	if rc == noReceiverGroup {
		rc = 0
	}
	if orc == noReceiverGroup {
		orc = 0
	}
	thisMax, otherMax := max(g.code, rc), max(o.code, orc)
	if r := cmpU64(thisMax, otherMax); r != 0 {
		return r
	}
	if r := cmpU64(uint64(g.invokeResolvePriority), uint64(o.invokeResolvePriority)); r != 0 {
		return r
	}
	if rc == thisMax && orc == thisMax {
		return cmpU64(g.code, o.code)
	}
	return cmpU64(rc, orc)
}

func (g TowerGroup) Less(o TowerGroup) bool { return g.Compare(o) < 0 }
