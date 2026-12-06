package semantic

import "testing"

// kindsBackend answers SymbolKind; other Backend methods are not called by the code under test.
type kindsBackend struct {
	Backend
	kinds map[SymbolHandle]SymbolKind
}

func (b kindsBackend) SymbolKind(h SymbolHandle) SymbolKind { return b.kinds[h] }

func TestCallReceiverKinds(t *testing.T) {
	class, lambda, extFun := ClassHandle(1), CallableHandle(2), CallableHandle(3)
	s := Semantic{kindsBackend{kinds: map[SymbolHandle]SymbolKind{class: KindClass, lambda: KindAnonymousFunction, extFun: KindFunction}}}
	ofClass := ReceiverOwner{Kind: OwnerClass, Symbol: class}
	ofLambda := ReceiverOwner{Kind: OwnerExtensionReceiverOf, Symbol: lambda}
	ofExtFun := ReceiverOwner{Kind: OwnerExtensionReceiverOf, Symbol: extFun}
	for _, tc := range []struct {
		name          string
		info          CallInfo
		dispatch, ext ReceiverKind
		implicit      ReceiverOwner
	}{
		{"no receivers", CallInfo{}, ReceiverNone, ReceiverNone, ReceiverOwner{}},
		{"explicit dispatch", CallInfo{HasDispatchReceiver: true}, ReceiverExplicit, ReceiverNone, ReceiverOwner{}},
		{"class this", CallInfo{HasDispatchReceiver: true, DispatchReceiverOwner: ofClass}, ReceiverImplicitThis, ReceiverNone, ofClass},
		{"extension function this", CallInfo{HasDispatchReceiver: true, DispatchReceiverOwner: ofExtFun}, ReceiverImplicitThis, ReceiverNone, ofExtFun},
		{"lambda this", CallInfo{HasExtensionRecv: true, ExtensionReceiverOwner: ofLambda}, ReceiverNone, ReceiverImplicitLambda, ofLambda},
		{"member extension", CallInfo{HasDispatchReceiver: true, DispatchReceiverOwner: ofClass, HasExtensionRecv: true, ExtensionReceiverOwner: ofLambda},
			ReceiverImplicitThis, ReceiverImplicitLambda, ofClass},
		{"member extension, explicit extension receiver", CallInfo{HasDispatchReceiver: true, DispatchReceiverOwner: ofClass, HasExtensionRecv: true},
			ReceiverImplicitThis, ReceiverExplicit, ofClass},
	} {
		c := Call{s, tc.info}
		if d, e, o := c.DispatchReceiverKind(), c.ExtensionReceiverKind(), c.ImplicitReceiver(); d != tc.dispatch || e != tc.ext || o != tc.implicit {
			t.Errorf("%s: got dispatch=%v extension=%v implicit=%v, want %v %v %v", tc.name, d, e, o, tc.dispatch, tc.ext, tc.implicit)
		}
	}
}
