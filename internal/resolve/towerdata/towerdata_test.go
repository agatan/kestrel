package towerdata

import (
	"sync"
	"testing"

	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
)

// Snapshots share the scope caches of local variables; GetScope on them from several
// goroutines must not race (go test -race).
func TestLocalVariableScopesOfSnapshotsConcurrently(t *testing.T) {
	var c Context
	c = c.AddLocalScope(NewLocalScope())
	x := sema.AllocCallable(sema.CallableLocalVariable, sema.CallableId{Package: sema.FqRoot, Name: sema.NewName("x")}, sema.Origin{Kind: sema.OriginLocal}, nil)
	c = c.AddLocalVariable(sema.NewName("x"), x)
	snapshots := []Context{c, c.CreateSnapshot(false), c.CreateSnapshot(true)}
	var wg sync.WaitGroup
	for i := range 8 {
		s := snapshots[i%len(snapshots)]
		wg.Go(func() {
			for j := range 200 {
				ty := sema.TypeId(j%7 + 1)
				s.LocalVariableScopes.GetScope(x, func() any { return j % 5 }, ty, func() memberscope.TypeScope { return nil })
			}
		})
	}
	wg.Wait()
}
