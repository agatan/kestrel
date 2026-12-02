package dfa

import (
	"testing"
	"time"
)

// A node with many labeled incoming edges (the entry of a finally block reached by many jumps):
// adding and looking up an edge is not linear in their number (review of Phase 7 part 3).
func TestManyLabeledIncomingEdges(t *testing.T) {
	run := func(n int) time.Duration {
		var c Cfg
		g := c.newGraph(GraphOwner{}, "g", GraphFunction)
		target := c.newNode(g, Node{Kind: NFinallyBlockEnter}, 0)
		sources := make([]NodeId, n)
		for i := range sources {
			sources[i] = c.newNode(g, Node{Kind: NJump}, 0)
		}
		start := time.Now()
		for i, s := range sources {
			c.addEdgeRaw(s, target, Forward, false, EdgeLabel{Kind: LabelNode, Node: NodeId(i)})
		}
		for _, s := range sources {
			if e := c.EdgeFrom(target, s); e.Label.Kind != LabelNode {
				t.Fatalf("edge from %d: %+v", s, e)
			}
			c.killEdge(s, target, false)
		}
		return time.Since(start)
	}
	run(1000)
	small, large := run(20000), run(160000)
	t.Logf("%v, %v", small, large)
	if large > 15*small {
		t.Fatalf("labeled incoming edges are quadratic: %v for 20,000, %v for 160,000", small, large)
	}
}
